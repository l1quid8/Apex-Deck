#if APEXDRIVER_PREVIEW && !APEX_DEV_HMR && !APEX_NIGHTLY
import AppKit
import ApplicationServices

/// Confirmation of the directory for a descriptor-relative operation.
/// Nothing in this proof is a pointer or activates a path component.
struct LiveDirectoryHit<H: Equatable>: Equatable {
  let bar, leaf, hit: H
  let bounds, field: CGRect
  let children: [H]
  let frames: [CGRect]

  func stillMatches(children: [H]?, bounds: CGRect?, frames: [CGRect?]) -> Bool {
    self.children == children && self.bounds == bounds && self.frames.map(Optional.some) == frames
  }

  init?(bar: H, bounds: CGRect, children: [H], frames: [CGRect], leaf: H, field: CGRect, hit: H) {
    guard hit == leaf || hit == bar, !children.contains(bar),
      children.last == leaf, frames.last == field, frames.count == children.count,
      (3...26).contains(frames.count), !bounds.isInfinite, !bounds.isEmpty,
      children.indices.allSatisfy({ i in
        !children.prefix(i).contains(children[i]) && !frames[i].isEmpty && !frames[i].isInfinite
          && bounds.contains(frames[i]) && (i == 0 || frames[i-1].maxX <= frames[i].minX)
      }) else { return nil }
    self.bar = bar
    self.bounds = bounds
    self.children = children
    self.frames = frames
    self.leaf = leaf
    self.field = field
    self.hit = hit
  }
}
#endif
