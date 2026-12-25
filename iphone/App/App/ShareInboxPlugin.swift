import Foundation
import Capacitor

/// Bridges the App Group `ShareInboxStore` to the phone web app.
/// Refuses to expose inbox contents while `AppLock` is locked.
@objc(ApexShareInboxPlugin)
public final class ApexShareInboxPlugin: CAPPlugin, CAPBridgedPlugin {
    public static let urlReceivedNotification = Notification.Name("ApexShareURLReceived")

    public let identifier = "ApexShareInboxPlugin"
    public let jsName = "ApexShareInbox"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "list", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "readFile", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "assign", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "unassign", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "consume", returnType: CAPPluginReturnPromise),
    ]

    private func openStore() -> ShareInboxStore? {
        guard let group = ShareInboxStore.configuredGroupIdentifier() else { return nil }
        return try? ShareInboxStore(appGroupIdentifier: group)
    }

    override public func load() {
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(inboxMayHaveChanged),
                           name: UIApplication.didBecomeActiveNotification, object: nil)
        center.addObserver(self, selector: #selector(inboxMayHaveChanged),
                           name: AppLock.didUnlock, object: nil)
        center.addObserver(self, selector: #selector(inboxMayHaveChanged),
                           name: ApexShareInboxPlugin.urlReceivedNotification, object: nil)
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    @objc private func inboxMayHaveChanged() {
        DispatchQueue.main.async { [weak self] in
            guard let self, !AppLock.shared.locked else { return }
            let batches = self.openStore()?.listBatches() ?? []
            guard !batches.isEmpty else { return }
            let pendingCount = batches.filter { $0.assigned == nil }.count
            self.notifyListeners("inboxChanged", data: [
                "pendingCount": pendingCount,
                "totalCount": batches.count,
            ])
        }
    }

    @objc func list(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            guard !AppLock.shared.locked else {
                call.resolve(["batches": []])
                return
            }
            guard let store = self.openStore() else {
                call.resolve(["batches": []])
                return
            }
            let batches: [[String: Any]] = store.listBatches().map { batch in
                var dict: [String: Any] = [
                    "id": batch.id,
                    "createdAt": batch.createdAt,
                    "text": batch.text,
                    "warnings": batch.warnings,
                    "files": batch.files.map { file in
                        [
                            "id": file.id,
                            "storedName": file.storedName,
                            "name": file.name,
                            "type": file.type,
                            "size": file.size,
                        ]
                    },
                ]
                if let assigned = batch.assigned {
                    var dest: [String: Any] = ["kind": assigned.kind, "key": assigned.key]
                    if let hostId = assigned.hostId { dest["hostId"] = hostId }
                    if let workspaceId = assigned.workspaceId { dest["workspaceId"] = workspaceId }
                    if let paneId = assigned.paneId { dest["paneId"] = paneId }
                    dict["assigned"] = dest
                }
                return dict
            }
            call.resolve(["batches": batches])
        }
    }

    @objc func readFile(_ call: CAPPluginCall) {
        guard let batchId = call.getString("batchId"),
              let storedName = call.getString("storedName") else {
            call.reject("Missing batchId or storedName.")
            return
        }
        DispatchQueue.main.async {
            guard !AppLock.shared.locked else {
                call.reject("App is locked.", "LOCKED")
                return
            }
            guard let store = self.openStore() else {
                call.reject("Share container is unavailable.")
                return
            }
            DispatchQueue.global(qos: .userInitiated).async {
                do {
                    let data = try store.readFileData(batchId: batchId, storedName: storedName)
                    let base64 = data.base64EncodedString()
                    DispatchQueue.main.async {
                        // The app can lock while the file is being read, so ask again before handing it over.
                        guard !AppLock.shared.locked else {
                            call.reject("App is locked.", "LOCKED")
                            return
                        }
                        call.resolve(["base64": base64])
                    }
                } catch {
                    DispatchQueue.main.async {
                        // Only these codes mean the file can never be read. The web app keeps the share for any other.
                        call.reject(error.localizedDescription, (error as? ShareInboxError)?.permanentReadCode)
                    }
                }
            }
        }
    }

    @objc func assign(_ call: CAPPluginCall) {
        guard let batchId = call.getString("batchId"),
              let rawDest = call.getObject("destination"),
              let kind = rawDest["kind"] as? String,
              let key = rawDest["key"] as? String,
              ["alfred", "new", "thread"].contains(kind),
              !key.isEmpty else {
            call.reject("Invalid batchId or destination.")
            return
        }
        let destination = ShareDestination(
            kind: kind,
            key: key,
            hostId: rawDest["hostId"] as? String,
            workspaceId: rawDest["workspaceId"] as? String,
            paneId: rawDest["paneId"] as? String
        )
        DispatchQueue.main.async {
            guard !AppLock.shared.locked else {
                call.reject("App is locked.", "LOCKED")
                return
            }
            guard let store = self.openStore() else {
                call.reject("Share container is unavailable.")
                return
            }
            do {
                _ = try store.assign(batchId: batchId, destination: destination)
                call.resolve(["ok": true])
            } catch {
                call.reject(error.localizedDescription)
            }
        }
    }

    @objc func unassign(_ call: CAPPluginCall) {
        guard let batchId = call.getString("batchId") else {
            call.reject("Missing batchId.")
            return
        }
        DispatchQueue.main.async {
            guard !AppLock.shared.locked else {
                call.reject("App is locked.", "LOCKED")
                return
            }
            guard let store = self.openStore() else {
                call.reject("Share container is unavailable.")
                return
            }
            do {
                _ = try store.assign(batchId: batchId, destination: nil)
                call.resolve(["ok": true])
            } catch {
                call.reject(error.localizedDescription)
            }
        }
    }

    @objc func consume(_ call: CAPPluginCall) {
        guard let batchId = call.getString("batchId") else {
            call.reject("Missing batchId.")
            return
        }
        DispatchQueue.main.async {
            guard !AppLock.shared.locked else {
                call.reject("App is locked.", "LOCKED")
                return
            }
            guard let store = self.openStore() else {
                call.reject("Share container is unavailable.")
                return
            }
            do {
                try store.consume(batchId: batchId)
                call.resolve(["ok": true])
            } catch {
                call.reject(error.localizedDescription)
            }
        }
    }
}
