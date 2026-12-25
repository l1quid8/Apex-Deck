import Foundation

/// Shared App Group inbox for content handed over by the "Ask Apex Deck" Action Extension.
/// Pure Foundation so it compiles into the main app, the Action Extension, and macOS Swift checks.
public enum ShareInboxError: Error, LocalizedError {
    case groupUnavailable(String)
    case invalidIdentifier
    case emptyPayload
    case fileTooLarge(String, Int)
    case totalTooLarge(Int)
    case tooManyFiles(Int)
    case fileMissing

    public var errorDescription: String? {
        switch self {
        case .groupUnavailable(let group): return "Shared container unavailable (\(group))."
        case .invalidIdentifier: return "Invalid share batch or file identifier."
        case .emptyPayload: return "Nothing shareable was found."
        case .fileTooLarge(let name, _): return "\(name) is too large to share."
        case .totalTooLarge: return "The shared items are too large to save together."
        case .tooManyFiles(let max): return "You can share up to \(max) files at once."
        case .fileMissing: return "Shared file not found."
        }
    }

    /// Set when reading again can never help. shareInbox.ts drops a file only for these.
    public var permanentReadCode: String? {
        switch self {
        case .fileMissing: return "FILE_MISSING"
        case .fileTooLarge, .invalidIdentifier: return "FILE_REFUSED"
        default: return nil
        }
    }
}

/// Counts what a share has taken in so far. Asked with a file's size before the file is read, so nothing
/// over the limits is ever in the extension's small memory.
public struct ShareBudget {
    public enum Answer: Equatable { case fits, fileTooLarge, totalReached, tooManyFiles }

    public private(set) var files = 0
    public private(set) var bytes = 0

    public init() {}

    public func answer(forBytes size: Int) -> Answer {
        if files >= ShareInboxStore.maxFilesPerBatch { return .tooManyFiles }
        if size > ShareInboxStore.maxFileBytes { return .fileTooLarge }
        if bytes + size > ShareInboxStore.maxTotalBytes { return .totalReached }
        return .fits
    }

    public mutating func take(_ size: Int) {
        files += 1
        bytes += size
    }
}

public struct ShareDestination: Codable, Equatable {
    public let kind: String // "alfred" | "new" | "thread"
    public let key: String
    public let hostId: String?
    public let workspaceId: String?
    public let paneId: String?

    public init(kind: String, key: String, hostId: String? = nil, workspaceId: String? = nil, paneId: String? = nil) {
        self.kind = kind
        self.key = key
        self.hostId = hostId
        self.workspaceId = workspaceId
        self.paneId = paneId
    }
}

public struct ShareFileEntry: Codable, Equatable {
    public let id: String
    public let storedName: String
    public let name: String
    public let type: String
    public let size: Int

    public init(id: String, storedName: String, name: String, type: String, size: Int) {
        self.id = id
        self.storedName = storedName
        self.name = name
        self.type = type
        self.size = size
    }
}

public struct ShareBatchManifest: Codable, Equatable {
    public let version: Int
    public let id: String
    public let createdAt: Int64
    public let text: String
    public let files: [ShareFileEntry]
    public let warnings: [String]
    public var assigned: ShareDestination?

    public init(
        version: Int = 1,
        id: String,
        createdAt: Int64,
        text: String,
        files: [ShareFileEntry],
        warnings: [String] = [],
        assigned: ShareDestination? = nil
    ) {
        self.version = version
        self.id = id
        self.createdAt = createdAt
        self.text = text
        self.files = files
        self.warnings = warnings
        self.assigned = assigned
    }
}

public struct ShareInputFile {
    public let name: String
    public let type: String
    public let data: Data

    public init(name: String, type: String, data: Data) {
        self.name = name
        self.type = type
        self.data = data
    }
}

public final class ShareInboxStore {
    public static let maxFilesPerBatch = 20
    /// Daemon RPC frames cap at 8 MiB; 5.5 MB raw stays comfortably under 8 MiB after base64 + JSON framing.
    public static let maxFileBytes = 5_500_000
    public static let maxTotalBytes = 20_000_000
    public static let maxTextBytes = 500_000
    public static let maxQueuedBatches = 16
    private static let staleTmpAge: TimeInterval = 600

    public let rootDirectory: URL
    private let fm = FileManager.default

    public init(appGroupIdentifier: String) throws {
        guard !appGroupIdentifier.isEmpty,
              !appGroupIdentifier.contains("$("),
              let container = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroupIdentifier) else {
            throw ShareInboxError.groupUnavailable(appGroupIdentifier)
        }
        var inbox = container.appendingPathComponent("ShareInbox", isDirectory: true)
        try FileManager.default.createDirectory(at: inbox, withIntermediateDirectories: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? inbox.setResourceValues(values)
        self.rootDirectory = inbox
    }

    public init(directory: URL) throws {
        var inbox = directory
        try FileManager.default.createDirectory(at: inbox, withIntermediateDirectories: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? inbox.setResourceValues(values)
        self.rootDirectory = inbox
    }

    /// Resolves the configured App Group ID from Info.plist (`APEXAppGroup`).
    public static func configuredGroupIdentifier(bundle: Bundle = .main) -> String? {
        guard let raw = bundle.object(forInfoDictionaryKey: "APEXAppGroup") as? String else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !trimmed.contains("$(") else { return nil }
        return trimmed
    }

    /// Strict allowlist for batch IDs and stored filenames: flat ASCII tokens, no traversal.
    public static func isSafeToken(_ token: String) -> Bool {
        guard !token.isEmpty, token.count <= 128, token != ".", token != "..", !token.contains("..") else {
            return false
        }
        return token.unicodeScalars.allSatisfy { scalar in
            (scalar.value >= 48 && scalar.value <= 57) || // 0-9
            (scalar.value >= 65 && scalar.value <= 90) || // A-Z
            (scalar.value >= 97 && scalar.value <= 122) || // a-z
            scalar == "-" || scalar == "_" || scalar == "."
        }
    }

    /// Produces a clean, safe display filename with a sensible extension fallback.
    public static func sanitizeFileName(_ raw: String, mimeType: String) -> String {
        let base = URL(fileURLWithPath: raw).lastPathComponent
        let decomposed = base.decomposedStringWithCanonicalMapping
        var cleaned = ""
        for scalar in decomposed.unicodeScalars {
            if scalar.properties.isDiacritic { continue }
            if (scalar.value >= 48 && scalar.value <= 57) ||
                (scalar.value >= 65 && scalar.value <= 90) ||
                (scalar.value >= 97 && scalar.value <= 122) ||
                scalar == "." || scalar == "_" || scalar == "-" {
                cleaned.unicodeScalars.append(scalar)
            } else {
                cleaned.append("-")
            }
        }
        while cleaned.contains("--") { cleaned = cleaned.replacingOccurrences(of: "--", with: "-") }
        // `isSafeToken` refuses "..", and one such name would fail the whole share.
        while cleaned.contains("..") { cleaned = cleaned.replacingOccurrences(of: "..", with: ".") }
        cleaned = cleaned.trimmingCharacters(in: CharacterSet(charactersIn: "-."))
        if cleaned.count > 80 {
            cleaned = String(cleaned.suffix(80)).trimmingCharacters(in: CharacterSet(charactersIn: "-."))
        }
        if !cleaned.isEmpty, cleaned.contains("."), !cleaned.hasSuffix(".") {
            return cleaned
        }
        let ext = Self.defaultExtension(for: mimeType)
        let stem = cleaned.isEmpty ? (mimeType.hasPrefix("image/") ? "image" : "file") : cleaned
        return ext.isEmpty ? stem : "\(stem).\(ext)"
    }

    private static func defaultExtension(for mimeType: String) -> String {
        switch mimeType.lowercased() {
        case "image/png": return "png"
        case "image/jpeg", "image/jpg": return "jpg"
        case "image/gif": return "gif"
        case "image/webp": return "webp"
        case "image/heic": return "heic"
        case "application/pdf": return "pdf"
        case "text/plain": return "txt"
        case "text/markdown": return "md"
        case "text/html": return "html"
        case "application/json": return "json"
        default: return ""
        }
    }

    private static func writeOptions() -> Data.WritingOptions {
        #if os(iOS)
        return [.atomic, .completeFileProtection]
        #else
        return [.atomic]
        #endif
    }

    private static func truncateUTF8(_ string: String, maxBytes: Int) -> (String, Bool) {
        let data = Data(string.utf8)
        guard data.count > maxBytes else { return (string, false) }
        var end = maxBytes
        while end > 0 && (data[end] & 0xC0) == 0x80 {
            end -= 1
        }
        let slice = String(decoding: data.prefix(end), as: UTF8.self)
        return (slice, true)
    }

    /// Atomically persists a new share batch into the App Group inbox.
    @discardableResult
    public func saveBatch(
        text rawText: String,
        files: [ShareInputFile],
        warnings initialWarnings: [String] = [],
        now: Date = Date()
    ) throws -> ShareBatchManifest {
        cleanupStaleTemporaries(now: now)

        var warnings = initialWarnings
        let trimmedText = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        let (safeText, textTruncated) = Self.truncateUTF8(trimmedText, maxBytes: Self.maxTextBytes)
        if textTruncated {
            warnings.append("Shared text was shortened to fit.")
        }

        var acceptedFiles: [ShareInputFile] = []
        var totalBytes = 0
        for file in files {
            if acceptedFiles.count >= Self.maxFilesPerBatch {
                warnings.append("Only the first \(Self.maxFilesPerBatch) files were included.")
                break
            }
            if file.data.count > Self.maxFileBytes {
                warnings.append("\(file.name) wasn’t attached (over 5 MB).")
                continue
            }
            if totalBytes + file.data.count > Self.maxTotalBytes {
                warnings.append("\(file.name) wasn’t attached (total share limit reached).")
                continue
            }
            totalBytes += file.data.count
            acceptedFiles.append(file)
        }

        guard !safeText.isEmpty || !acceptedFiles.isEmpty else {
            throw ShareInboxError.emptyPayload
        }

        let createdAt = Int64((now.timeIntervalSince1970 * 1000.0).rounded())
        let id = "\(String(format: "%013lld", createdAt))-\(UUID().uuidString.lowercased())"
        let tmpDir = rootDirectory.appendingPathComponent(".tmp-\(id)", isDirectory: true)
        let filesDir = tmpDir.appendingPathComponent("files", isDirectory: true)
        let finalDir = rootDirectory.appendingPathComponent(id, isDirectory: true)

        try fm.createDirectory(at: filesDir, withIntermediateDirectories: true)
        do {
            var entries: [ShareFileEntry] = []
            for (index, file) in acceptedFiles.enumerated() {
                let displayName = Self.sanitizeFileName(file.name, mimeType: file.type)
                let storedName = String(format: "%02d-%@", index, displayName)
                guard Self.isSafeToken(storedName) else { throw ShareInboxError.invalidIdentifier }
                let dest = filesDir.appendingPathComponent(storedName)
                try file.data.write(to: dest, options: Self.writeOptions())
                entries.append(ShareFileEntry(
                    id: "f\(index)",
                    storedName: storedName,
                    name: displayName,
                    type: file.type.isEmpty ? "application/octet-stream" : file.type,
                    size: file.data.count
                ))
            }

            let manifest = ShareBatchManifest(
                version: 1,
                id: id,
                createdAt: createdAt,
                text: safeText,
                files: entries,
                warnings: warnings,
                assigned: nil
            )
            let encoded = try JSONEncoder().encode(manifest)
            try encoded.write(to: tmpDir.appendingPathComponent("manifest.json"), options: Self.writeOptions())
            try fm.moveItem(at: tmpDir, to: finalDir)
            pruneExcessBatches(keeping: id)
            return manifest
        } catch {
            try? fm.removeItem(at: tmpDir)
            throw error
        }
    }

    /// Lists all valid batches, oldest first. Corrupt directories are skipped safely.
    public func listBatches() -> [ShareBatchManifest] {
        guard let children = try? fm.contentsOfDirectory(
            at: rootDirectory,
            includingPropertiesForKeys: [.isDirectoryKey],
            options: [.skipsHiddenFiles]
        ) else {
            return []
        }

        var result: [ShareBatchManifest] = []
        let decoder = JSONDecoder()
        for url in children {
            let folderName = url.lastPathComponent
            guard Self.isSafeToken(folderName) else { continue }
            let manifestURL = url.appendingPathComponent("manifest.json")
            guard let data = try? Data(contentsOf: manifestURL),
                  let manifest = try? decoder.decode(ShareBatchManifest.self, from: data),
                  manifest.version == 1,
                  manifest.id == folderName,
                  manifest.files.allSatisfy({ Self.isSafeToken($0.storedName) }) else {
                continue
            }
            result.append(manifest)
        }
        return result.sorted { a, b in
            if a.createdAt != b.createdAt { return a.createdAt < b.createdAt }
            return a.id < b.id
        }
    }

    /// Returns the count of pending (unassigned) batches.
    public func pendingCount() -> Int {
        listBatches().filter { $0.assigned == nil }.count
    }

    /// Reads the raw bytes of a file inside a validated batch.
    public func readFileData(batchId: String, storedName: String) throws -> Data {
        guard Self.isSafeToken(batchId), Self.isSafeToken(storedName) else {
            throw ShareInboxError.invalidIdentifier
        }
        let batchDir = rootDirectory.appendingPathComponent(batchId, isDirectory: true)
        let manifestURL = batchDir.appendingPathComponent("manifest.json")
        guard fm.fileExists(atPath: manifestURL.path) else { throw ShareInboxError.fileMissing }
        // A manifest that can't be read right now is thrown as it is: that isn't the same as a missing file.
        let manifest = try JSONDecoder().decode(ShareBatchManifest.self, from: Data(contentsOf: manifestURL))
        guard manifest.files.contains(where: { $0.storedName == storedName }) else {
            throw ShareInboxError.fileMissing
        }
        let fileURL = batchDir.appendingPathComponent("files", isDirectory: true).appendingPathComponent(storedName)
        guard fm.fileExists(atPath: fileURL.path) else {
            throw ShareInboxError.fileMissing
        }
        let size = (try? fileURL.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
        guard size <= Self.maxFileBytes else {
            throw ShareInboxError.fileTooLarge(storedName, size)
        }
        return try Data(contentsOf: fileURL)
    }

    /// Persists a destination assignment onto a batch so it survives app restarts until sent or cleared.
    @discardableResult
    public func assign(batchId: String, destination: ShareDestination?) throws -> ShareBatchManifest {
        guard Self.isSafeToken(batchId) else { throw ShareInboxError.invalidIdentifier }
        let manifestURL = rootDirectory
            .appendingPathComponent(batchId, isDirectory: true)
            .appendingPathComponent("manifest.json")
        guard fm.fileExists(atPath: manifestURL.path) else { throw ShareInboxError.fileMissing }
        var manifest = try JSONDecoder().decode(ShareBatchManifest.self, from: Data(contentsOf: manifestURL))
        manifest.assigned = destination
        let encoded = try JSONEncoder().encode(manifest)
        try encoded.write(to: manifestURL, options: Self.writeOptions())
        return manifest
    }

    /// Deletes a batch permanently after it has been sent or discarded.
    public func consume(batchId: String) throws {
        guard Self.isSafeToken(batchId) else { throw ShareInboxError.invalidIdentifier }
        let dir = rootDirectory.appendingPathComponent(batchId, isDirectory: true)
        if fm.fileExists(atPath: dir.path) {
            try fm.removeItem(at: dir)
        }
    }

    /// Keeps the number of shares nobody has placed yet bounded, oldest out first and never the new one.
    /// A share placed in a draft is never pruned: it goes when that draft is sent or cleared.
    private func pruneExcessBatches(keeping newestId: String) {
        let waiting = listBatches().filter { $0.assigned == nil }
        guard waiting.count > Self.maxQueuedBatches else { return }
        for stale in waiting.filter({ $0.id != newestId }).prefix(waiting.count - Self.maxQueuedBatches) {
            evictIfStillWaiting(batchId: stale.id)
        }
    }

    /// The app can place a share while the extension is pruning. Moving the folder aside first means the
    /// app can no longer change it, so what the manifest says then is final.
    func evictIfStillWaiting(batchId: String) {
        guard Self.isSafeToken(batchId) else { return }
        let dir = rootDirectory.appendingPathComponent(batchId, isDirectory: true)
        let aside = rootDirectory.appendingPathComponent(".tmp-evict-\(batchId)", isDirectory: true)
        guard (try? fm.moveItem(at: dir, to: aside)) != nil else { return }
        if let data = try? Data(contentsOf: aside.appendingPathComponent("manifest.json")),
           let latest = try? JSONDecoder().decode(ShareBatchManifest.self, from: data),
           latest.assigned == nil {
            try? fm.removeItem(at: aside)
        } else {
            try? fm.moveItem(at: aside, to: dir)
        }
    }

    private func cleanupStaleTemporaries(now: Date) {
        guard let children = try? fm.contentsOfDirectory(
            at: rootDirectory,
            includingPropertiesForKeys: [.contentModificationDateKey],
            options: []
        ) else { return }
        for url in children where url.lastPathComponent.hasPrefix(".tmp-") {
            let modified = (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
            if now.timeIntervalSince(modified) > Self.staleTmpAge {
                try? fm.removeItem(at: url)
            }
        }
    }
}
