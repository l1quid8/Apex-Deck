#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import Foundation
import SpikeCore

/// Keep titles, metadata, nearby text and addresses in this process. The
/// Host can still check every heading, ref, frame and action for the exact
/// requested prefix. The raw rows remain pinned through final delivery.
enum LiveResultProjection {
  private static func title(_ element: LiveElement) -> String {
    (element.label.isEmpty ? element.value ?? "" : element.label).trimmingCharacters(in:.whitespacesAndNewlines)
  }

  private static func marked(_ text: String) -> Bool {
    let value = text.split(whereSeparator:\.isWhitespace).joined(separator:" ").lowercased()
    if ["visit site","learn more","shop now","install","watch"].contains(value) { return true }
    let lead = value.prefix { !":·•".contains($0) }.trimmingCharacters(in:.whitespaces)
    return ["ad","advertisement","sponsored","promoted"].contains(lead)
  }

  private static func frame(_ item: LiveElement) -> CGRect? {
    let a = item.frame
    guard a.count == 4, a[2] > 0, a[3] > 0 else { return nil }
    return CGRect(x:a[0],y:a[1],width:a[2],height:a[3])
  }

  static func privateRows<H: Equatable>(_ read: LiveObservation, entries: [String:LiveEntry<H>],
    links: [H], titles: [[UInt16]], headings: [H], position: UInt64) -> [String:Any]? {
    guard (1...5).contains(position), links.count >= position, links.count == titles.count,
      headings.count == position, read.windowTitle.isEmpty,
      read.image == nil, read.withheld == nil, read.elements.count == entries.count,
      read.elements.count < LiveObservationBuilder.maxElements,
      read.elements.allSatisfy({ !marked($0.label) && !marked($0.value ?? "") }) else { return nil }
    let text = read.elements.filter { ["AXHeading","AXStaticText"].contains($0.role) }
    var candidates = [(link:LiveElement,heading:LiveElement)]()
    var seen = Set<String>()
    for link in read.elements where link.role == "AXLink" {
      guard let box = frame(link), !link.label.isEmpty else { continue }
      let children = text.filter { item in
        guard let rect = frame(item), box.contains(rect) else { return false }
        let name = title(item)
        guard !name.isEmpty, link.label.utf8.starts(with:name.utf8) else { return false }
        let tail = link.label.dropFirst(name.count)
        return item.role == "AXHeading" && tail.isEmpty ||
          (tail.first?.isWhitespace == true && tail.contains(where:{ !$0.isWhitespace }))
      }
      if children.isEmpty { continue }
      let headings = children.filter { $0.role == "AXHeading" }
      let key = link.label.split(whereSeparator:\.isWhitespace).joined(separator:" ").lowercased()
      guard headings.count == 1, let heading = headings.first, heading.enabled, heading.actions.isEmpty,
        link.enabled, link.actions == ["press"],
        seen.insert(key).inserted else { return nil }
      candidates.append((link,heading))
    }
    guard candidates.count == links.count else { return nil }
    candidates.sort { $0.link.frame[1] < $1.link.frame[1] }
    var elements = [[String:Any]]()
    var bottom: CGFloat = 0
    var common: CGRect?
    for (index,pair) in candidates.enumerated() {
      guard let box = frame(pair.link), box.minY >= bottom, let entry = entries[pair.link.ref],
        entry.handle == links[index], let anchor = entries[pair.heading.ref],
        !titles[index].isEmpty, pair.link.label.utf16.starts(with:titles[index] + [32]),
        title(pair.heading).utf16.elementsEqual(titles[index]) ||
          title(pair.heading).utf16.elementsEqual(pair.link.label.utf16) else { return nil }
      bottom = box.maxY
      let strip = CGRect(x:box.minX,y:0,width:box.width,height:1)
      common = common?.intersection(strip) ?? strip
      guard common?.isEmpty == false else { return nil }
      if index >= position { continue }
      guard anchor.handle == headings[index] else { return nil }
      for item in [pair.link,pair.heading] {
        elements.append(["ref":item.ref,"label":"Result \(index+1)","role":item.role,"enabled":true,
          "frame":item.frame,"value":NSNull(),"actions":item.actions])
      }
    }
    return ["view":read.view,"scene":read.scene,"app":read.app,"window_title":"",
      "image_size":read.imageSize,"elements":elements,"image":NSNull(),"withheld":NSNull()]
  }
}
#endif
