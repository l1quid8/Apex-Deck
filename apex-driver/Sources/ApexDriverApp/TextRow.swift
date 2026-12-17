import SwiftUI

/// The one row that takes key. Borderless, one line, Enter sends and Esc keeps
/// the draft.
struct TextRow: View {
    @Bindable var controller: IslandController
    @FocusState private var focused: Bool
    var actions: IslandActions

    var body: some View {
        HStack(spacing: 8) {
            Text("›")
                .font(.system(size: 16, weight: .regular))
                .foregroundStyle(IslandView.local)
                .accessibilityHidden(true)
            TextField(controller.muted ? "Mic muted · Type…" : "Type a correction…",
                      text: Binding(get: { controller.draft },
                                    set: { controller.updateDraft($0) }))
                .textFieldStyle(.plain)
                .font(.system(size: 14.5))
                .foregroundStyle(.white)
                .focused($focused)
                .onSubmit { controller.submitDraft() }
                .onExitCommand { controller.dismissText() }
                .accessibilityLabel("Type a correction")
            if !controller.draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                Button(action: controller.submitDraft) {
                    Image(systemName: "arrow.up")
                        .font(.system(size: 10, weight: .bold))
                        .foregroundStyle(.black)
                        .frame(width: 22, height: 22)
                        .background(.white, in: .circle)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Send correction")
            }
        }
        .padding(.horizontal, 18)
        .frame(height: IslandLayout.shelfHeight)
        .background(IslandView.ink)
        .overlay(alignment: .top) { Rectangle().fill(.white.opacity(0.08)).frame(height: 1) }
        .onAppear { focused = true }
        .onChange(of: controller.model.phase) { _, phase in
            focused = phase == .typing
        }
    }
}
