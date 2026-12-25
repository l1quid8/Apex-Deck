// swiftc iphone/App/Shared/ShareInboxStore.swift tests/native/ShareInboxStoreChecks.swift -o /tmp/share-inbox-check
import Foundation

@main
struct ShareInboxStoreChecks {
    static func main() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("apex-share-check-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let store = try ShareInboxStore(directory: root)

        // 1. Atomic save, list, readFileData, and filename sanitization
        let pngBytes = Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
        let saved = try store.saveBatch(
            text: "  'Default' is cramped.  ",
            files: [ShareInputFile(name: "../../weird café shot.png", type: "image/png", data: pngBytes)],
            now: Date(timeIntervalSince1970: 1_700_000_000)
        )
        precondition(saved.text == "'Default' is cramped.")
        precondition(saved.files.count == 1)
        precondition(saved.files[0].name == "weird-cafe-shot.png")
        precondition(!saved.files[0].storedName.contains("/"))
        precondition(!saved.files[0].storedName.contains(".."))

        let listed = store.listBatches()
        precondition(listed == [saved])
        precondition(store.pendingCount() == 1)

        let readBack = try store.readFileData(batchId: saved.id, storedName: saved.files[0].storedName)
        precondition(readBack == pngBytes)

        // 2. Path traversal and unknown identifiers are rejected
        for bad in ["../escape", "a/b", "..", ".", "", "a..b"] {
            precondition(!ShareInboxStore.isSafeToken(bad))
            do {
                _ = try store.readFileData(batchId: bad, storedName: saved.files[0].storedName)
                fatalError("Accepted unsafe batchId \(bad)")
            } catch {}
            do {
                _ = try store.readFileData(batchId: saved.id, storedName: bad)
                fatalError("Accepted unsafe storedName \(bad)")
            } catch {}
        }

        // 3. Assign, survive store reopen, unassign, and consume
        let dest = ShareDestination(kind: "thread", key: "local:pane-1", hostId: "local", paneId: "pane-1")
        let assigned = try store.assign(batchId: saved.id, destination: dest)
        precondition(assigned.assigned == dest)
        precondition(store.pendingCount() == 0)

        let reopened = try ShareInboxStore(directory: root)
        let afterRestart = reopened.listBatches()
        precondition(afterRestart.count == 1 && afterRestart[0].assigned == dest)

        let unassigned = try reopened.assign(batchId: saved.id, destination: nil)
        precondition(unassigned.assigned == nil)
        precondition(reopened.pendingCount() == 1)

        try reopened.consume(batchId: saved.id)
        precondition(reopened.listBatches().isEmpty)

        // 4. Oversized file is skipped with a warning while text survives; empty payload fails
        let huge = Data(count: ShareInboxStore.maxFileBytes + 1)
        let partial = try store.saveBatch(
            text: "Bug report",
            files: [ShareInputFile(name: "clip.mov", type: "video/quicktime", data: huge)],
            now: Date(timeIntervalSince1970: 1_700_000_001)
        )
        precondition(partial.files.isEmpty)
        precondition(partial.warnings.count == 1 && partial.warnings[0].contains("clip.mov"))
        try store.consume(batchId: partial.id)

        do {
            _ = try store.saveBatch(text: "   ", files: [ShareInputFile(name: "clip.mov", type: "video/quicktime", data: huge)])
            fatalError("Accepted empty payload after skipping oversized file")
        } catch ShareInboxError.emptyPayload {}

        // 5. UTF-8 truncation preserves valid UTF-8 and warns
        let longText = String(repeating: "é", count: ShareInboxStore.maxTextBytes)
        let truncated = try store.saveBatch(text: longText, files: [], now: Date(timeIntervalSince1970: 1_700_000_002))
        precondition(truncated.text.utf8.count <= ShareInboxStore.maxTextBytes)
        precondition(truncated.warnings.contains { $0.contains("shortened") })
        try store.consume(batchId: truncated.id)

        // 6. Corrupt folder is ignored and excess batches are bounded to maxQueuedBatches
        let corrupt = root.appendingPathComponent("corrupt-batch", isDirectory: true)
        try FileManager.default.createDirectory(at: corrupt, withIntermediateDirectories: true)
        try Data("not json".utf8).write(to: corrupt.appendingPathComponent("manifest.json"))

        for i in 0..<(ShareInboxStore.maxQueuedBatches + 4) {
            _ = try store.saveBatch(
                text: "note \(i)",
                files: [],
                now: Date(timeIntervalSince1970: 1_700_001_000 + Double(i))
            )
        }
        let bounded = store.listBatches()
        precondition(bounded.count == ShareInboxStore.maxQueuedBatches)
        precondition(bounded.first?.text == "note 4")
        precondition(bounded.last?.text == "note \(ShareInboxStore.maxQueuedBatches + 3)")

        // 7. Overflow pruning drops the oldest unplaced shares and never one placed in a draft.
        for batch in bounded {
            try store.consume(batchId: batch.id)
        }
        let pinnedOld = try store.saveBatch(
            text: "pinned draft",
            files: [],
            now: Date(timeIntervalSince1970: 1_700_002_000)
        )
        _ = try store.assign(
            batchId: pinnedOld.id,
            destination: ShareDestination(kind: "alfred", key: "alfred")
        )
        for i in 1..<(ShareInboxStore.maxQueuedBatches + 2) {
            _ = try store.saveBatch(
                text: "unassigned \(i)",
                files: [],
                now: Date(timeIntervalSince1970: 1_700_002_000 + Double(i))
            )
        }
        let afterUnassignedOverflow = store.listBatches()
        precondition(afterUnassignedOverflow.count == ShareInboxStore.maxQueuedBatches + 1)
        precondition(store.pendingCount() == ShareInboxStore.maxQueuedBatches)
        precondition(afterUnassignedOverflow.contains(where: { $0.id == pinnedOld.id }))
        precondition(!afterUnassignedOverflow.contains(where: { $0.text == "unassigned 1" }))
        precondition(afterUnassignedOverflow.contains(where: { $0.text == "unassigned 2" }))
        precondition(afterUnassignedOverflow.contains(where: { $0.text == "unassigned \(ShareInboxStore.maxQueuedBatches + 1)" }))

        // Place every remaining share in a draft, then save a new one: every draft keeps its share.
        for batch in afterUnassignedOverflow where batch.assigned == nil {
            _ = try store.assign(
                batchId: batch.id,
                destination: ShareDestination(kind: "thread", key: "local:\(batch.id)", hostId: "local", paneId: batch.id)
            )
        }
        let brandNew = try store.saveBatch(
            text: "brand new share",
            files: [],
            now: Date(timeIntervalSince1970: 1_700_003_000)
        )
        let afterAllAssigned = store.listBatches()
        precondition(afterAllAssigned.count == afterUnassignedOverflow.count + 1)
        precondition(afterAllAssigned.contains(where: { $0.id == pinnedOld.id }))

        // 8. A share placed after pruning picked it, but before it was removed, stays.
        _ = try store.assign(batchId: brandNew.id, destination: dest)
        store.evictIfStillWaiting(batchId: brandNew.id)
        precondition(store.listBatches().contains(where: { $0.id == brandNew.id && $0.assigned == dest }))
        _ = try store.assign(batchId: brandNew.id, destination: nil)
        store.evictIfStillWaiting(batchId: brandNew.id)
        precondition(!store.listBatches().contains(where: { $0.id == brandNew.id }))

        // 9. Repeated dots in a name don't fail the share.
        let dotted = try store.saveBatch(text: "", files: [ShareInputFile(name: "report..final...pdf", type: "application/pdf", data: pngBytes)])
        precondition(dotted.files[0].name == "report.final.pdf")
        let dottedBytes = try store.readFileData(batchId: dotted.id, storedName: dotted.files[0].storedName)
        precondition(dottedBytes == pngBytes)

        // 10. Only a file that is really gone is reported as gone. An unreadable manifest is not.
        func readCode(_ batchId: String, _ storedName: String) -> String {
            do { _ = try store.readFileData(batchId: batchId, storedName: storedName); return "read" }
            catch { return (error as? ShareInboxError)?.permanentReadCode ?? "later" }
        }
        precondition(readCode(dotted.id, "09-unknown.pdf") == "FILE_MISSING")
        precondition(readCode("unknown-batch", "00-a.pdf") == "FILE_MISSING")
        precondition(readCode(dotted.id, "../a.pdf") == "FILE_REFUSED")
        try Data("not json".utf8).write(to: root.appendingPathComponent(dotted.id).appendingPathComponent("manifest.json"))
        precondition(readCode(dotted.id, dotted.files[0].storedName) == "later")

        // 11. The size limits are answered from sizes alone, before anything is read.
        var budget = ShareBudget()
        precondition(budget.answer(forBytes: ShareInboxStore.maxFileBytes) == .fits)
        precondition(budget.answer(forBytes: ShareInboxStore.maxFileBytes + 1) == .fileTooLarge)
        for _ in 0..<3 { budget.take(ShareInboxStore.maxFileBytes) }
        precondition(budget.answer(forBytes: ShareInboxStore.maxFileBytes) == .totalReached)
        precondition(budget.answer(forBytes: 1_000) == .fits)
        while budget.files < ShareInboxStore.maxFilesPerBatch { budget.take(1) }
        precondition(budget.answer(forBytes: 1) == .tooManyFiles)

        print("Passed ShareInboxStore atomic save, sanitization, traversal guard, assign/unassign/consume, limits and bounds")
    }
}
