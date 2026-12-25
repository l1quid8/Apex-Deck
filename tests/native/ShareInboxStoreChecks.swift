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

        print("Passed ShareInboxStore atomic save, sanitization, traversal guard, assign/unassign/consume, limits and bounds")
    }
}
