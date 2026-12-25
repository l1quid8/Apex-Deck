import UIKit
import ImageIO
import UniformTypeIdentifiers

struct ExtractedSharePayload {
    var text: String
    var files: [ShareInputFile]
    var warnings: [String]
}

/// The files a share has taken in, held to the store's limits as they arrive.
final class ShareIntake {
    private(set) var files: [ShareInputFile] = []
    private(set) var warnings: [String] = []
    private var budget = ShareBudget()
    private var saidTooMany = false

    /// False once no more files fit, so the next ones aren't even opened.
    var takesMoreFiles: Bool {
        guard budget.answer(forBytes: 0) == .tooManyFiles else { return true }
        if !saidTooMany {
            saidTooMany = true
            warn("Only the first \(ShareInboxStore.maxFilesPerBatch) files were included.")
        }
        return false
    }

    /// Whether a file of this size may be read. Says why when it may not.
    func admits(_ name: String, bytes: Int) -> Bool {
        guard takesMoreFiles else { return false }
        switch budget.answer(forBytes: bytes) {
        case .fits: return true
        case .totalReached: warn("\(name) wasn’t attached (total share limit reached).")
        default: warn("\(name) wasn’t attached (over 5 MB).")
        }
        return false
    }

    func add(_ file: ShareInputFile) {
        guard admits(file.name, bytes: file.data.count) else { return }
        budget.take(file.data.count)
        files.append(file)
    }

    func warn(_ message: String) { warnings.append(message) }
}

/// Extracts text, URLs, embedded RTFD note images, photos, and files from `NSExtensionItem`s
/// while staying well inside iOS App Extension memory limits (~120 MB).
enum SharePayloadExtractor {
    /// Re-encode/downscale oversized images so they fit cleanly under `ShareInboxStore.maxFileBytes` (5.5 MB).
    private static let imageTargetBytes = 4_500_000
    private static let maxImageDimension: CGFloat = 2400
    /// A picture with more pixels is made smaller before it is encoded; encoding it whole could run out of memory.
    private static let maxEncodedPixels: CGFloat = 12_000_000

    static func extract(from extensionItems: [Any]) async -> ExtractedSharePayload {
        var textParts: [String] = []
        var urlParts: [String] = []
        let intake = ShareIntake()

        func appendText(_ raw: String?) {
            guard let raw else { return }
            let cleaned = raw
                .replacingOccurrences(of: "\u{FFFC}", with: "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            guard !cleaned.isEmpty else { return }
            if !textParts.contains(cleaned) {
                textParts.append(cleaned)
            }
        }

        func appendURL(_ url: URL) {
            let value = url.absoluteString.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !value.isEmpty else { return }
            if !urlParts.contains(value) {
                urlParts.append(value)
            }
        }

        for any in extensionItems {
            guard let item = any as? NSExtensionItem else { continue }
            let providers = item.attachments ?? []
            var itemProducedContent = false

            for provider in providers {
                let filesBefore = intake.files.count
                let handled = await extractProvider(
                    provider,
                    appendText: { appendText($0); itemProducedContent = true },
                    appendURL: { appendURL($0); itemProducedContent = true },
                    intake: intake
                )
                if handled || intake.files.count > filesBefore { itemProducedContent = true }
            }

            // Fallback to NSExtensionItem metadata when no attachment provided text.
            if !itemProducedContent {
                appendText(item.attributedTitle?.string)
                appendText(item.attributedContentText?.string)
            } else if textParts.isEmpty {
                appendText(item.attributedContentText?.string)
            }
        }

        // Append shared web URLs unless already present in the shared text.
        let joinedText = textParts.joined(separator: "\n\n")
        for link in urlParts where !joinedText.contains(link) {
            textParts.append(link)
        }

        return ExtractedSharePayload(
            text: textParts.joined(separator: "\n\n"),
            files: intake.files,
            warnings: intake.warnings
        )
    }

    private static func extractProvider(
        _ provider: NSItemProvider,
        appendText: (String) -> Void,
        appendURL: (URL) -> Void,
        intake: ShareIntake
    ) async -> Bool {
        // 1. Flat RTFD (Apple Notes rich notes with inline screenshots + text)
        if provider.hasItemConformingToTypeIdentifier(UTType.flatRTFD.identifier) {
            if await extractRTFD(provider: provider, typeId: UTType.flatRTFD.identifier,
                                 appendText: appendText, intake: intake) {
                return true
            }
        }

        // 2. Images (Photos, screenshots, UIImage attachments)
        if let imageType = firstConformingType(provider, to: .image) {
            if await extractImage(provider: provider, typeId: imageType,
                                  intake: intake) {
                return true
            }
        }

        // 3. Explicit file URLs (PDFs, text files, videos, documents from Files/Notes)
        // Checked BEFORE plain text so `notes.txt` (which advertises both public.plain-text & public.file-url)
        // is attached as a file instead of pasting `file:///...` as text.
        if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
            if await extractFileURL(provider: provider, typeId: UTType.fileURL.identifier,
                                    intake: intake) {
                return true
            }
        }

        // 4. Web URLs (Safari, links)
        if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
            if let value = try? await provider.loadItem(forTypeIdentifier: UTType.url.identifier) {
                if let url = value as? URL {
                    if url.isFileURL {
                        return ingestFileURL(url, suggestedName: provider.suggestedName,
                                             intake: intake)
                    } else {
                        appendURL(url)
                        return true
                    }
                } else if let data = value as? Data,
                          let string = String(data: data, encoding: .utf8),
                          let url = URL(string: string.trimmingCharacters(in: .whitespacesAndNewlines)) {
                    if !url.isFileURL {
                        appendURL(url)
                        return true
                    }
                }
            }
        }

        // 5. Plain text
        if let textType = firstConformingType(provider, to: .plainText) {
            if let value = try? await provider.loadItem(forTypeIdentifier: textType) {
                if let url = value as? URL, url.isFileURL {
                    return ingestFileURL(url, suggestedName: provider.suggestedName,
                                         intake: intake)
                }
                if let str = value as? String {
                    appendText(str)
                    return true
                }
                if let astr = value as? NSAttributedString {
                    appendText(astr.string)
                    return true
                }
                if let data = value as? Data, let str = String(data: data, encoding: .utf8) {
                    appendText(str)
                    return true
                }
            }
        }

        // 6. HTML fallback (only when plain text wasn't present).
        // UIKit's HTML NSAttributedString importer uses WebCore and must run on the main thread.
        if provider.hasItemConformingToTypeIdentifier(UTType.html.identifier) {
            if let value = try? await provider.loadItem(forTypeIdentifier: UTType.html.identifier) {
                let htmlData: Data? = (value as? Data) ?? (value as? String)?.data(using: .utf8)
                if let htmlData, let parsed = await MainActor.run(body: {
                    try? NSAttributedString(
                        data: htmlData,
                        options: [.documentType: NSAttributedString.DocumentType.html, .characterEncoding: String.Encoding.utf8.rawValue],
                        documentAttributes: nil
                    ).string
                }) {
                    appendText(parsed)
                    return true
                }
            }
        }

        // 7. Generic file/data fallback (e.g. PDF or binary provider without public.file-url)
        if let firstType = provider.registeredTypeIdentifiers.first {
            if await extractFileURL(provider: provider, typeId: firstType,
                                    intake: intake) {
                return true
            }
        }

        return false
    }

    /// Has the provider write its item to a file of our own, so its size is known before any of it is in memory.
    /// The caller removes the returned file's folder.
    private static func loadFile(_ provider: NSItemProvider, typeId: String) async -> URL? {
        await withCheckedContinuation { (continuation: CheckedContinuation<URL?, Never>) in
            _ = provider.loadFileRepresentation(forTypeIdentifier: typeId) { url, _ in
                // The provider deletes its file when this returns.
                guard let url else { continuation.resume(returning: nil); return }
                let folder = FileManager.default.temporaryDirectory
                    .appendingPathComponent("share-\(UUID().uuidString)", isDirectory: true)
                let own = folder.appendingPathComponent(url.lastPathComponent)
                do {
                    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                    try FileManager.default.moveItem(at: url, to: own)
                    continuation.resume(returning: own)
                } catch {
                    try? FileManager.default.removeItem(at: folder)
                    continuation.resume(returning: nil)
                }
            }
        }
    }

    private static func discard(_ url: URL) {
        try? FileManager.default.removeItem(at: url.deletingLastPathComponent())
    }

    private static func firstConformingType(_ provider: NSItemProvider, to target: UTType) -> String? {
        for identifier in provider.registeredTypeIdentifiers {
            if let ut = UTType(identifier), ut.conforms(to: target) {
                return identifier
            }
        }
        return nil
    }

    private static func extractRTFD(
        provider: NSItemProvider,
        typeId: String,
        appendText: (String) -> Void,
        intake: ShareIntake
    ) async -> Bool {
        let data: Data?
        if let url = await loadFile(provider, typeId: typeId) {
            defer { discard(url) }
            guard isFileSizeAllowed(url, name: url.lastPathComponent, limit: ShareInboxStore.maxTotalBytes, intake: intake) else {
                return false
            }
            data = try? Data(contentsOf: url)
        } else {
            guard let value = try? await provider.loadItem(forTypeIdentifier: typeId) else { return false }
            if let raw = value as? Data {
                data = raw
            } else if let url = value as? URL, url.isFileURL {
                guard isFileSizeAllowed(url, name: url.lastPathComponent, limit: ShareInboxStore.maxTotalBytes, intake: intake) else {
                    return false
                }
                data = try? Data(contentsOf: url)
            } else {
                data = nil
            }
        }
        guard let data,
              let attributed = try? NSAttributedString(
                data: data,
                options: [.documentType: NSAttributedString.DocumentType.rtfd],
                documentAttributes: nil
              ) else {
            return false
        }

        var produced = false
        let plain = attributed.string.replacingOccurrences(of: "\u{FFFC}", with: "").trimmingCharacters(in: .whitespacesAndNewlines)
        if !plain.isEmpty {
            appendText(plain)
            produced = true
        }

        var attachmentIndex = 0
        attributed.enumerateAttribute(.attachment, in: NSRange(location: 0, length: attributed.length)) { value, _, stop in
            guard let attachment = value as? NSTextAttachment else { return }
            guard intake.takesMoreFiles else { stop.pointee = true; return }
            attachmentIndex += 1
            let fallbackName = attachment.fileWrapper?.preferredFilename ?? "note-image-\(attachmentIndex).png"
            if let contents = attachment.fileWrapper?.regularFileContents, !contents.isEmpty {
                let mime = mimeType(forFilename: fallbackName, utType: attachment.fileType)
                if mime.hasPrefix("image/"), contents.count > imageTargetBytes,
                   let compressed = compressImageData(contents, name: fallbackName) {
                    intake.add(compressed)
                    produced = true
                } else if contents.count <= ShareInboxStore.maxFileBytes {
                    intake.add(ShareInputFile(name: fallbackName, type: mime, data: contents))
                    produced = true
                } else {
                    intake.warn("\(fallbackName) wasn’t attached (over 5 MB).")
                }
            } else if let image = attachment.image ?? attachment.image(forBounds: attachment.bounds, textContainer: nil, characterIndex: 0) {
                if let encoded = encodeUIImage(image, baseName: "note-image-\(attachmentIndex)") {
                    intake.add(encoded)
                    produced = true
                }
            }
        }
        return produced
    }

    private static func extractImage(
        provider: NSItemProvider,
        typeId: String,
        intake: ShareIntake
    ) async -> Bool {
        guard intake.takesMoreFiles else { return true }
        if let url = await loadFile(provider, typeId: typeId) {
            defer { discard(url) }
            // Some apps hand over a live image, which has no picture file to write. Those are loaded below.
            if isPicture(url) {
                return ingestImageFile(url, suggestedName: provider.suggestedName, typeId: typeId, intake: intake)
            }
        }
        guard let value = try? await provider.loadItem(forTypeIdentifier: typeId) else { return false }
        if let url = value as? URL, url.isFileURL {
            return ingestImageFile(url, suggestedName: provider.suggestedName, typeId: typeId,
                                   intake: intake)
        }
        if let image = value as? UIImage {
            if let encoded = encodeUIImage(image, baseName: provider.suggestedName ?? "image") {
                intake.add(encoded)
                return true
            }
            return false
        }
        if let data = value as? Data {
            let name = provider.suggestedName ?? defaultImageName(for: typeId)
            let mime = mimeType(forFilename: name, utType: typeId)
            if data.count <= imageTargetBytes {
                intake.add(ShareInputFile(name: name, type: mime, data: data))
                return true
            }
            if let compressed = compressImageData(data, name: name) {
                intake.add(compressed)
                return true
            }
            intake.warn("\(name) wasn’t attached (over 5 MB).")
            return true
        }
        return false
    }

    private static func isPicture(_ url: URL) -> Bool {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil) else { return false }
        return CGImageSourceGetType(source) != nil && CGImageSourceGetCount(source) > 0
    }

    private static func extractFileURL(
        provider: NSItemProvider,
        typeId: String,
        intake: ShareIntake
    ) async -> Bool {
        guard intake.takesMoreFiles else { return true }
        // A file URL is only an address. Anything else is content, whose size has to be known first.
        if typeId != UTType.fileURL.identifier, let url = await loadFile(provider, typeId: typeId) {
            defer { discard(url) }
            return ingestFileURL(url, suggestedName: provider.suggestedName, typeId: typeId, intake: intake)
        }
        guard let value = try? await provider.loadItem(forTypeIdentifier: typeId) else { return false }
        if let url = value as? URL, url.isFileURL {
            return ingestFileURL(url, suggestedName: provider.suggestedName, typeId: typeId,
                                 intake: intake)
        }
        if let data = value as? Data {
            let name = provider.suggestedName ?? "file"
            let mime = mimeType(forFilename: name, utType: typeId)
            guard data.count <= ShareInboxStore.maxFileBytes else {
                intake.warn("\(name) wasn’t attached (over 5 MB).")
                return true
            }
            intake.add(ShareInputFile(name: name, type: mime, data: data))
            return true
        }
        return false
    }

    private static func ingestFileURL(
        _ url: URL,
        suggestedName: String?,
        typeId: String? = nil,
        intake: ShareIntake
    ) -> Bool {
        let accessed = url.startAccessingSecurityScopedResource()
        defer { if accessed { url.stopAccessingSecurityScopedResource() } }

        let filename = url.lastPathComponent.isEmpty ? (suggestedName ?? "file") : url.lastPathComponent
        let mime = mimeType(forFilename: filename, utType: typeId)

        if mime.hasPrefix("image/") {
            return ingestImageFile(url, suggestedName: filename, typeId: typeId,
                                   intake: intake)
        }

        guard intake.admits(filename, bytes: fileSize(url)) else { return true }
        guard let data = try? Data(contentsOf: url, options: .mappedIfSafe) else {
            intake.warn("Couldn’t read \(filename).")
            return true
        }
        intake.add(ShareInputFile(name: filename, type: mime, data: data))
        return true
    }

    private static func ingestImageFile(
        _ url: URL,
        suggestedName: String?,
        typeId: String?,
        intake: ShareIntake
    ) -> Bool {
        let accessed = url.startAccessingSecurityScopedResource()
        defer { if accessed { url.stopAccessingSecurityScopedResource() } }

        let filename = url.lastPathComponent.isEmpty ? (suggestedName ?? defaultImageName(for: typeId)) : url.lastPathComponent
        let mime = mimeType(forFilename: filename, utType: typeId)
        guard intake.takesMoreFiles else { return true }
        let size = fileSize(url)

        if size > 0 && size <= imageTargetBytes, let data = try? Data(contentsOf: url, options: .mappedIfSafe) {
            intake.add(ShareInputFile(name: filename, type: mime, data: data))
            return true
        }

        // Low-memory CGImageSource thumbnail downsample so huge camera photos don't OOM the extension.
        if let compressed = downsampleImageFile(url, name: filename) {
            intake.add(compressed)
            return true
        }

        intake.warn("\(filename) wasn’t attached (over 5 MB).")
        return true
    }

    private static func fileSize(_ url: URL) -> Int {
        (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
    }

    private static func isFileSizeAllowed(_ url: URL, name: String, limit: Int, intake: ShareIntake) -> Bool {
        if fileSize(url) > limit {
            let limitMB = max(1, limit / 1_000_000)
            intake.warn("\(name) wasn’t attached (over \(limitMB) MB).")
            return false
        }
        return true
    }

    private static func encodeUIImage(_ image: UIImage, baseName: String) -> ShareInputFile? {
        let stem = URL(fileURLWithPath: baseName).deletingPathExtension().lastPathComponent
        let safeStem = stem.isEmpty ? "image" : stem
        if image.size.width * image.scale * image.size.height * image.scale <= maxEncodedPixels {
            if let png = image.pngData(), png.count <= imageTargetBytes {
                return ShareInputFile(name: "\(safeStem).png", type: "image/png", data: png)
            }
            for quality in [CGFloat(0.85), 0.72, 0.55] {
                if let jpeg = image.jpegData(compressionQuality: quality), jpeg.count <= ShareInboxStore.maxFileBytes {
                    return ShareInputFile(name: "\(safeStem).jpg", type: "image/jpeg", data: jpeg)
                }
            }
        }
        // Final fallback: resize to maxImageDimension and JPEG compress.
        let scale = min(1.0, maxImageDimension / max(image.size.width, image.size.height, 1.0))
        let newSize = CGSize(width: max(1, (image.size.width * scale).rounded()), height: max(1, (image.size.height * scale).rounded()))
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        let resized = UIGraphicsImageRenderer(size: newSize, format: format).image { _ in
            image.draw(in: CGRect(origin: .zero, size: newSize))
        }
        guard let jpeg = resized.jpegData(compressionQuality: 0.78), jpeg.count <= ShareInboxStore.maxFileBytes else {
            return nil
        }
        return ShareInputFile(name: "\(safeStem).jpg", type: "image/jpeg", data: jpeg)
    }

    private static func downsampleImageFile(_ url: URL, name: String) -> ShareInputFile? {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
        return downsampleImageSource(source, name: name)
    }

    private static func compressImageData(_ data: Data, name: String) -> ShareInputFile? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        return downsampleImageSource(source, name: name)
    }

    private static func downsampleImageSource(_ source: CGImageSource, name: String) -> ShareInputFile? {
        let stem = URL(fileURLWithPath: name).deletingPathExtension().lastPathComponent
        let safeStem = stem.isEmpty ? "image" : stem
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: false,
            kCGImageSourceThumbnailMaxPixelSize: Int(maxImageDimension),
        ]
        guard let cgImage = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else {
            return nil
        }
        let uiImage = UIImage(cgImage: cgImage)
        for quality in [CGFloat(0.85), 0.72, 0.55] {
            if let jpeg = uiImage.jpegData(compressionQuality: quality), jpeg.count <= ShareInboxStore.maxFileBytes {
                return ShareInputFile(name: "\(safeStem).jpg", type: "image/jpeg", data: jpeg)
            }
        }
        return nil
    }

    private static func defaultImageName(for typeId: String?) -> String {
        if let typeId, let ut = UTType(typeId), let ext = ut.preferredFilenameExtension {
            return "image.\(ext)"
        }
        return "image.png"
    }

    private static func mimeType(forFilename name: String, utType typeId: String?) -> String {
        let ext = URL(fileURLWithPath: name).pathExtension
        if !ext.isEmpty, let ut = UTType(filenameExtension: ext), let mime = ut.preferredMIMEType {
            return mime
        }
        if let typeId, let ut = UTType(typeId), let mime = ut.preferredMIMEType {
            return mime
        }
        return "application/octet-stream"
    }
}
