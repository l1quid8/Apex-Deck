import Carbon.HIToolbox
import Foundation
import Testing
@testable import ApexDriverApp

private final class FakeLoginItemService: LoginItemService {
    var status: LoginItemStatus
    var registerResult: Result<LoginItemStatus, Error>?
    var unregisterResult: Result<LoginItemStatus, Error>?
    var openedSettings = 0
    var registerCalls = 0
    var unregisterCalls = 0

    init(status: LoginItemStatus) {
        self.status = status
    }

    func register() throws {
        registerCalls += 1
        guard let registerResult else {
            status = .enabled
            return
        }
        switch registerResult {
        case .success(let next):
            status = next
        case .failure(let error):
            throw error
        }
    }

    func unregister() throws {
        unregisterCalls += 1
        guard let unregisterResult else {
            status = .disabled
            return
        }
        switch unregisterResult {
        case .success(let next):
            status = next
        case .failure(let error):
            throw error
        }
    }

    func openSettings() {
        openedSettings += 1
    }
}

private struct FakeError: Error {}

struct LoginItemTests {
    @Test func toggleEnablesAndDisablesCleanly() {
        let fake = FakeLoginItemService(status: .disabled)
        let manager = LoginItemManager(service: fake)

        #expect(manager.toggle() == .enabled)
        #expect(fake.registerCalls == 1)
        #expect(fake.openedSettings == 0)
        #expect(manager.status == .enabled)

        #expect(manager.toggle() == .disabled)
        #expect(fake.unregisterCalls == 1)
        #expect(manager.status == .disabled)
    }

    @Test func requiresApprovalOpensSystemSettingsAndAllowsDisable() {
        let fake = FakeLoginItemService(status: .disabled)
        fake.registerResult = .success(.requiresApproval)
        let manager = LoginItemManager(service: fake)

        #expect(manager.toggle() == .requiresApproval)
        #expect(fake.openedSettings == 1)
        #expect(manager.status == .requiresApproval)

        // Toggling while approval is pending unregisters cleanly.
        #expect(manager.toggle() == .disabled)
        #expect(fake.unregisterCalls == 1)
        #expect(manager.status == .disabled)
    }

    @Test func throwingRegisterHonorsLiveStatus() {
        let fake = FakeLoginItemService(status: .disabled)
        fake.registerResult = .failure(FakeError())
        let manager = LoginItemManager(service: fake)
        #expect(manager.enable() == .failedToEnable)
        #expect(fake.openedSettings == 0)

        // If register threw launchDeniedByUser while leaving requiresApproval, open Settings.
        let denied = FakeLoginItemService(status: .requiresApproval)
        denied.registerResult = .failure(FakeError())
        let deniedManager = LoginItemManager(service: denied)
        #expect(deniedManager.enable() == .requiresApproval)
        #expect(denied.openedSettings == 1)

        // If register threw alreadyRegistered while already enabled, treat as enabled.
        let already = FakeLoginItemService(status: .enabled)
        already.registerResult = .failure(FakeError())
        let alreadyManager = LoginItemManager(service: already)
        #expect(alreadyManager.enable() == .enabled)
        #expect(already.openedSettings == 0)
    }

    @Test func throwingUnregisterHonorsLiveStatus() {
        let stuck = FakeLoginItemService(status: .enabled)
        stuck.unregisterResult = .failure(FakeError())
        #expect(LoginItemManager(service: stuck).disable() == .failedToDisable)

        let gone = FakeLoginItemService(status: .disabled)
        gone.unregisterResult = .failure(FakeError())
        #expect(LoginItemManager(service: gone).disable() == .disabled)
    }

    @Test func unavailableServiceFailsClosedWithoutCallingRegister() {
        let fake = FakeLoginItemService(status: .unavailable)
        let manager = LoginItemManager(service: fake)
        #expect(manager.toggle() == .unavailable)
        #expect(manager.enable() == .unavailable)
        #expect(manager.disable() == .unavailable)
        #expect(fake.registerCalls == 0)
        #expect(fake.unregisterCalls == 0)
    }

    @Test func detectsLoginItemAndBackgroundLaunchEvents() {
        let loginEvent = NSAppleEventDescriptor.appleEvent(
            withEventClass: AEEventClass(kCoreEventClass),
            eventID: AEEventID(kAEOpenApplication),
            targetDescriptor: nil,
            returnID: AEReturnID(kAutoGenerateReturnID),
            transactionID: AETransactionID(kAnyTransactionID)
        )
        loginEvent.setParam(
            NSAppleEventDescriptor(enumCode: DescType(keyAELaunchedAsLogInItem)),
            forKeyword: AEKeyword(keyAEPropData)
        )
        #expect(LoginItemManager.isBackgroundLaunch(appleEvent: loginEvent, arguments: ["ApexDriverApp"]))

        let serviceEvent = NSAppleEventDescriptor.appleEvent(
            withEventClass: AEEventClass(kCoreEventClass),
            eventID: AEEventID(kAEOpenApplication),
            targetDescriptor: nil,
            returnID: AEReturnID(kAutoGenerateReturnID),
            transactionID: AETransactionID(kAnyTransactionID)
        )
        serviceEvent.setParam(
            NSAppleEventDescriptor(enumCode: DescType(keyAELaunchedAsServiceItem)),
            forKeyword: AEKeyword(keyAEPropData)
        )
        #expect(LoginItemManager.isBackgroundLaunch(appleEvent: serviceEvent, arguments: ["ApexDriverApp"]))

        let normalOpen = NSAppleEventDescriptor.appleEvent(
            withEventClass: AEEventClass(kCoreEventClass),
            eventID: AEEventID(kAEOpenApplication),
            targetDescriptor: nil,
            returnID: AEReturnID(kAutoGenerateReturnID),
            transactionID: AETransactionID(kAnyTransactionID)
        )
        #expect(!LoginItemManager.isBackgroundLaunch(appleEvent: normalOpen, arguments: ["ApexDriverApp"]))
        #expect(!LoginItemManager.isBackgroundLaunch(appleEvent: nil, arguments: ["ApexDriverApp"]))
        #expect(LoginItemManager.isBackgroundLaunch(appleEvent: nil, arguments: ["ApexDriverApp", "--background"]))
    }
}

struct FocusMemoryTests {
    @Test func freshRememberReplacesOrClearsPreviousApp() {
        var memory = FocusMemory<String>()
        memory.remember(frontmost: "Notes", current: "ApexDriver", preservingExisting: false)
        #expect(memory.previous == "Notes")

        // Opening while already frontmost clears stale focus.
        memory.remember(frontmost: "ApexDriver", current: "ApexDriver", preservingExisting: false)
        #expect(memory.previous == nil)
    }

    @Test func resurfacingUpdatesExternalAppAndPreservesWhenAlreadyActive() {
        var memory = FocusMemory<String>()
        memory.remember(frontmost: "Notes", current: "ApexDriver", preservingExisting: false)

        // Pressing Option+Space again while consent is already frontmost keeps Notes.
        memory.remember(frontmost: "ApexDriver", current: "ApexDriver", preservingExisting: true)
        #expect(memory.previous == "Notes")

        // Switching to Safari while consent stays open, then pressing Option+Space,
        // updates focus target so dismissing consent returns to Safari.
        memory.remember(frontmost: "Safari", current: "ApexDriver", preservingExisting: true)
        #expect(memory.previous == "Safari")
    }

    @Test func restoreOnlyReturnsLivingAppWhenActiveAndAlwaysClears() {
        var memory = FocusMemory<String>()
        memory.remember(frontmost: "Notes", current: "ApexDriver", preservingExisting: false)
        #expect(memory.takeForRestore(isActive: false, isTerminated: { _ in false }) == nil)
        #expect(memory.previous == nil)

        memory.remember(frontmost: "Safari", current: "ApexDriver", preservingExisting: false)
        #expect(memory.takeForRestore(isActive: true, isTerminated: { _ in true }) == nil)
        #expect(memory.previous == nil)

        memory.remember(frontmost: "Safari", current: "ApexDriver", preservingExisting: false)
        #expect(memory.takeForRestore(isActive: true, isTerminated: { _ in false }) == "Safari")
        #expect(memory.previous == nil)
    }
}
