import SwiftUI
import WidgetKit

private struct Entry: TimelineEntry {
    let date = Date()
}

private struct Provider: TimelineProvider {
    func placeholder(in context: Context) -> Entry { Entry() }
    func getSnapshot(in context: Context, completion: @escaping (Entry) -> Void) { completion(Entry()) }
    func getTimeline(in context: Context, completion: @escaping (Timeline<Entry>) -> Void) {
        completion(Timeline(entries: [Entry()], policy: .never))
    }
}

private struct AlfredLauncher: View {
    @Environment(\.widgetFamily) private var family
    private var home: URL? {
        guard let scheme = Bundle.main.object(forInfoDictionaryKey: "APEXAppURLScheme") as? String,
              ["apexdeck", "apexdeck-nightly", "apexdeck-dev"].contains(scheme) else { return nil }
        return URL(string: "\(scheme)://alfred")
    }

    var body: some View {
        HStack {
            VStack(alignment: .leading, spacing: 8) {
                Image(systemName: "bubble.left.fill").font(.title).foregroundStyle(.mint)
                Spacer()
                Text("Alfred").font(.title2.bold())
                Text("Open chat").font(.caption.weight(.medium)).foregroundStyle(.secondary)
            }
            Spacer()
            if family == .systemMedium, let home {
                Link(destination: home.appendingPathComponent("actions")) {
                    Label("iPhone actions", systemImage: "calendar.badge.plus")
                        .font(.subheadline.weight(.semibold))
                        .padding(12)
                        .background(.mint.opacity(0.15), in: RoundedRectangle(cornerRadius: 14))
                }
            }
        }
        .widgetURL(home)
        .containerBackground(.background, for: .widget)
    }
}

@main
struct AlfredWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "AlfredLauncher", provider: Provider()) { _ in AlfredLauncher() }
            .configurationDisplayName("Alfred")
            .description("Open Alfred or review an action on this iPhone.")
            .supportedFamilies([.systemSmall, .systemMedium])
    }
}
