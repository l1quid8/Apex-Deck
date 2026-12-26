import SwiftUI

/// The one row that takes key. Borderless, one line, Enter sends and Esc keeps
/// the draft.
struct TextRow: View {
    @Bindable var controller: IslandController
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 8) {
            Text("›")
                .font(.system(size: 16, weight: .regular))
                .foregroundStyle(controller.finish.localWaveColor)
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
            if controller.model.draftTooLong {
                Text("Shorten to send")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(controller.finish.cloudWaveColor)
                    .fixedSize()
                    .accessibilityLabel("Instruction too long. Shorten it to send.")
            } else {
                // Keep the editor's accessibility frame stable as typing enables Send.
                let canSend = controller.model.canSubmitDraft
                Button(action: controller.submitDraft) {
                    Image(systemName: "arrow.up")
                        .font(.system(size: 10, weight: .bold))
                        .foregroundStyle(.black)
                        .frame(width: 22, height: 22)
                        .background(.white, in: .circle)
                }
                .buttonStyle(.plain)
                .disabled(!canSend || controller.busy)
                .opacity(canSend ? 1 : 0)
                .accessibilityHidden(!canSend)
                .accessibilityLabel("Send correction")
            }
        }
        .padding(.horizontal, 18)
        .frame(height: IslandLayout.shelfHeight)
        .background(controller.finish == .glass ? Color.clear : IslandView.ink)
        .overlay(alignment: .top) { Rectangle().fill(.white.opacity(controller.finish.shelfDividerOpacity)).frame(height: 1) }
        #if APEX_DRIVER_PRACTICE
        .task {
            // Reopening over an existing shelf can mount the field before
            // the nonactivating panel is key. Let AppKit finish that handoff.
            await Task.yield()
            if !Task.isCancelled && controller.canBecomeKey { focused = true }
        }
        #else
        .onAppear { focused = true }
        #endif
        .onChange(of: controller.canBecomeKey) { _, open in focused = open }
        // Once the session is over the field only holds the keys, behind the sentence that says so.
        .opacity(controller.isLive ? 1 : 0)
        .overlay {
            if !controller.isLive, let message = controller.shelf { ShelfRow(message: message, finish: controller.finish) }
        }
    }
}
