import CoreGraphics
import Foundation

/// One line of text recognized in the bound window's frame. `box` is global top-left points.
public struct LiveTextLine: Equatable {
  public let text: String
  public let box: CGRect
  public init(text: String, box: CGRect) { self.text = text; self.box = box }
}

/// What a ref made from a recognized line remembers. Private to the helper: never on the wire.
/// The entry's own handle, role, frame and signature are the backing element's (the element under the
/// text's centre), so revalidation compares like with like; `point` is where a click lands.
public struct LiveRecognized: Equatable {
  public let point: CGPoint
  public let box: CGRect
  /// `LiveTextMerge.key` of the text, for the re-check right before a click.
  public let text: String
  public let backingRole: String
  public let backingFrame: CGRect
  public let backingSignature: String
  /// The backing element exactly as read (`LiveExact`).
  public let backingExact: LiveExact?
  public init(point: CGPoint, box: CGRect, text: String, backingRole: String, backingFrame: CGRect, backingSignature: String,
              backingExact: LiveExact? = nil) {
    self.point = point; self.box = box; self.text = text
    self.backingRole = backingRole; self.backingFrame = backingFrame; self.backingSignature = backingSignature
    self.backingExact = backingExact
  }
}

/// Which recognized lines become items (docs/apexdriver/visible-text-targets.md). Pure.
public enum LiveTextMerge {
  public static let maxLines = 120
  /// Roles whose label names the container, not the text inside it: never evidence that a line is covered.
  static let containerRoles: Set<String> = ["AXList", "AXScrollArea", "AXTable", "AXOutline", "AXTabGroup", "AXMenu",
    "AXGroup", "AXWebArea", "AXSplitGroup"]

  /// Vision's box (normalized to the frame, origin bottom-left) in global top-left points.
  public static func globalBox(_ normalized: CGRect, windowFrame: CGRect) -> CGRect {
    CGRect(x: windowFrame.minX + normalized.minX * windowFrame.width,
           y: windowFrame.minY + (1 - normalized.maxY) * windowFrame.height,
           width: normalized.width * windowFrame.width, height: normalized.height * windowFrame.height)
  }

  /// Text compared case- and whitespace-insensitively (Vision drops the spaces in CJK text).
  public static func key(_ s: String) -> String {
    String(LiveText.clean(s, limit: 1000).lowercased().unicodeScalars.filter { !$0.properties.isWhitespace }.map(Character.init))
  }

  /// The lines worth publishing, in reading order: inside the window, clear of the Island and of every
  /// secure field, not already shown by an accessibility item, not noise, at most `maxLines` and `room`.
  public static func select<H>(_ lines: [LiveTextLine], nodes: [LiveNode<H>], windowFrame: CGRect, exempt: [CGRect],
                               room: Int) -> [LiveTextLine] {
    guard room > 0 else { return [] }
    let window = windowFrame.insetBy(dx: -LiveVerifier.frameTolerance, dy: -LiveVerifier.frameTolerance)
    let secure = nodes.filter { $0.subrole == "AXSecureTextField" || $0.role == "AXSecureTextField" }.compactMap(\.frame)
    let shown: [(frame: CGRect, keys: [String])] = nodes.compactMap { n in
      guard let f = n.frame, !containerRoles.contains(n.role) else { return nil }
      let keys = [key(n.label), n.value.map(key) ?? ""].filter { $0.count >= 2 }
      return keys.isEmpty ? nil : (f, keys)
    }
    let kept = lines.filter { line in
      let text = key(line.text)
      guard text.count >= 2, text.contains(where: { $0.isLetter || $0.isNumber }) else { return false }
      guard window.contains(line.box) else { return false }
      guard !exempt.contains(where: { $0.intersects(line.box) }), !secure.contains(where: { $0.intersects(line.box) }) else { return false }
      let centre = CGPoint(x: line.box.midX, y: line.box.midY)
      return !shown.contains { item in item.frame.contains(centre) && item.keys.contains { $0.contains(text) || text.contains($0) } }
    }
    let ordered = kept.sorted { (Int((($0.box.minY) / 8).rounded(.down)), $0.box.minX) < (Int((($1.box.minY) / 8).rounded(.down)), $1.box.minX) }
    return Array(ordered.prefix(min(maxLines, room)))
  }

  /// The re-check right before a click: exactly the same words, ignoring only case and spacing. No tolerance
  /// for recognition noise: titles that differ by one character ("Jazz Session 1" / "Jazz Session 2") are
  /// different targets, so a near match refuses the click (`content_changed`) and the model looks again.
  public static func sameText(_ a: String, _ b: String) -> Bool {
    let x = key(a)
    return !x.isEmpty && x == key(b)
  }
}
