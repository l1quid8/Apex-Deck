"""Select native Linux admission or carry the deployed fix into historical release source.

This runs only in the updater's disposable, unprivileged build checkout. It is
read-only for native releases, which keep their jail-gated local CLI route.
Unknown admission or phone routing changes refuse preparation before writing.
"""

import hashlib
import re
from pathlib import Path


class CompatibilityError(RuntimeError):
    pass


COMMAND = Path("crates/apex-host/src/command.rs")
TEST_NAME = "vps_update_allow_compatibility"
TEST_BEGIN = "    // BEGIN apex VPS update compatibility check\n"
TEST_END = "    // END apex VPS update compatibility check\n"

# SHA-256 of whitespace-normalized, complete bounded Rust function regions,
# taken from v0.9.4 (10f47ca9e504) and the deployed fix (02f3a24f8659).
# Accepting a new shape requires reviewing its routing and updating these
# guards; a textual anchor match alone never authorizes changing admission.
OLD_ADMISSION = "69ee66d1646cc02a183962f13fb0a11600cabda05270f2912206b5b3a155a4d4"
FIXED_ADMISSION = "a65f6cf2c822915a0af4726bf135ae7fb0efd9c96d8eea5dafb974737012df8e"
FIXED_ADMIN = "12335605e14aed64c3653030e46c9ee94688a0dbf1f3a42b8683d2cb1698fce5"
OLD_DEVICE = {
    "a161df9cb58f99cc01d9340e5b1aecadc0d979cf7ce519a9e4486f4b83ab00b7",  # 0.9.4 folder exception
    "b581d41490c714c63d6dcf73967ee5a641dd17f72eeb8bab23f625362797bbb7",  # deployed fix's parent
}
FIXED_DEVICE = {
    "eebb5d7df273f7a50a285dde9b22e88586058744bd99460b8da40da3f1e9947b",  # 0.9.4 folder exception retained
    "7b449061993815f5a8a76ad708ec53171a7c70d4dec184f450cabd79eaea7fa6",  # 02f3a24
}

PUBLIC_SIGNATURE = "    pub async fn call_with_client_capability(self: &Arc<Self>, command: Command, capability: apex_core::GeneratedUiCapability) -> Result<Value, String> {\n"
ADMIT_HEADER = '''        self.admit(command, capability, cfg!(target_os = "linux")).await
    }

    /// `local_admin` is true only for local socket/SSH stdio calls on Linux.
    /// Linux has no signed UI broker, so the Mac app sends room actions there
    /// unsigned (desktop/provenance.mjs needsAttestation) and SSH login is the
    /// trust boundary. Assistant commands and paired phones keep the gate.
    async fn admit(self: &Arc<Self>, command: Command, capability: apex_core::GeneratedUiCapability, local_admin: bool) -> Result<Value, String> {
'''
ADMIN_METHOD = '''    /// Protected room actions the Mac app sends unsigned to a Linux host.
    /// Room posts in assistant rooms are not here; they stay protected.
    pub fn is_room_admin(&self) -> bool {
        matches!(self, Self::RoomDecide { .. } | Self::RoomAnswer { .. } | Self::RoomCreate { .. } | Self::RoomImport { .. } | Self::RoomFork { .. } | Self::RoomUpdateParticipant { .. } | Self::RoomAddParticipant { .. } | Self::RoomRemoveParticipant { .. } | Self::RoomSetOptions { .. } | Self::RoomForgetAllowed { .. } | Self::RoomSetPlan { .. } | Self::RoomMount { .. })
    }

'''


def _digest(text):
    return hashlib.sha256(re.sub(r"\s+", "", text).encode()).hexdigest()


def _one(text, anchor):
    if text.count(anchor) != 1:
        raise CompatibilityError(f"Unsupported release source: expected one {anchor.strip()!r}")
    return text.index(anchor)


def _regions(text):
    start = _one(text, PUBLIC_SIGNATURE)
    end = _one(text, "    /// Called only with the peer ID")
    device = _one(text, "    pub async fn call_from_device(")
    try:
        device_end = text.index('        #[cfg(feature="test-support")]', device)
    except ValueError as error:
        raise CompatibilityError("Unsupported release source: phone routing boundary missing") from error
    if not start < end < device < device_end:
        raise CompatibilityError("Unsupported release source: admission boundaries moved")
    return text[start:end], text[device:device_end]


def _fixed_shape(text):
    admission, device = _regions(text)
    if _digest(admission) != FIXED_ADMISSION or _digest(device) not in FIXED_DEVICE:
        raise CompatibilityError("Unsupported or partial Linux room-action compatibility routing")
    start = _one(text, "    pub fn is_room_admin(")
    try:
        end = text.index("\n    }", start) + len("\n    }")
    except ValueError as error:
        raise CompatibilityError("Incomplete Linux room-action method") from error
    if _digest(text[start:end]) != FIXED_ADMIN or text.count("    async fn admit(") != 1:
        raise CompatibilityError("Unsupported or partial Linux room-action allowlist")


# Reviewed native routes include the recorded jail verdict, the confined phone
# entry point and the raw socket receipt gate. Never inject the legacy bypass
# into a release with this admission architecture.
NATIVE_PAIRED_ROUTES = {
    "0ab8298d292308d4aad9231658dd87655b1e8e52a462957e37df2f0af0353702",
    "a2c878a5c68ea03a94d15820ed489c6828ccc15ad4779ad552b10f3171d6da2b",
}
# The outer admission code is identical in both releases. Review the peer
# decoder, the complete transfer variant and its dispatch arm as one unit so
# a new transfer cannot be installed with the earlier unbound decoder.
PAIRED_COMMAND_REGIONS = (
    ("    fn from_device_json(", "    /// How the host admits this command."),
    ("\n    PersonalTransfer {", "\n    PersonalArchive {"),
    ("\n            PersonalTransfer { request,", "\n            PersonalArchive {"),
)
NATIVE_PAIRED_COMMANDS = {
    (  # Fixed transfer route
        "5e1fed9f8a50502738e89e1cb5fbecb9efa7b92af60dff71dfb035558acbaf2c",
        "491c0f4b1df53b243b05ddc2a24b25c57fb9afd18ad1465a8955c3926d99427a",
        "21b4300baead945f95cb17688015cc87338a1af42677f1422d84a77efea606a4",
    ),
    (  # Paired moves derive the endpoint from the authenticated peer
        "9c6e04da07223f4a1c928f201a1942fcaefe54eb0ea3708c8802c89f2112bc16",
        "d7051f94aa678baa4b4efd878373ca03635c669eb8031bcd50a5034aa352d1f6",
        "015779ccc0fb5fde1a8f95228ab37a11278ac1ec88e82eb6aa0158be3f6ac6c2",
    ),
}
# The revision-aware routes also bind the creator at admission. Pin both
# command variants and their dispatch blocks to this admission family only.
REVISION_ROUTES = {
    "ab618b3afa86a1823e68bd8907b19e4dce46cc0569a44d7a8a5c8196a12df878",
    "60da59d62d03869b2f64de9737933b4fc53c0edc6fa91a8569cde305b8d213ab",
}
REVISION_REGIONS = PAIRED_COMMAND_REGIONS + (
    ("\n    PersonalCreate {", "\n    PersonalProjectDelegate {"),
    ("\n            PersonalCreate { mut input,", "\n            PersonalProjectDelegate { input }"),
)
REVISION_COMMANDS = {
    (
        "36d259fa0a248d727e3525bfa0d3f2170e30895ef6880c981c6b6b172cda6eea",
        "1ae0f819a9306ef18abb3cf9dd0f1815f35a23aa89b8b6e7289a10b60cddfc7e",
        "015779ccc0fb5fde1a8f95228ab37a11278ac1ec88e82eb6aa0158be3f6ac6c2",
        "6402c3eb87f26e2cadd6e8a5d6ffc1b6aac13b623b7a30ffc2b2f3e1bc4535e5",
        "f26801aa319dc475b77b1698b12ed56caaed4a8145e4be37100cbed972ad138f",
    ),
}
NATIVE_REGIONS = (
    ("pub fn local_linux_cli_surface(", "fn reply<T:", {
        "a3704e5a993f7614d5fd51420b2feb06d6cfd341870031bb66a24a6641aa2bf3",
        # PrintTurn exposes its optional thread to the existing assistant-room check.
        "99b6d3ceed44be167062c03462f13ef28e4e0cf577ff1de52e12e31019a5a006",
    }),
    ("    pub async fn call_with_client_capability(", "    // Tests of downstream behavior", {
        "527fd0f45c92aa4a6c39de64832278e4041601b78fd1074828021279dc7dacb8",  # before Search Deck
        "c12ab17d9445b51ea339e30e998e8c198bff8b6376567d308a0a186a74eaa873",  # connection-bound search admission
        # Receipts may also carry the saves attested on Linux (receipt_admits):
        # open commands everywhere else; on Linux they now need a paired device
        # or the installed window's receipt (apex-daemon access_effect). Tightens.
        "dfb11fae8703145064bc6099ab42d059c94ef23217f6201de269d5e6ccd03661",
        # Adds only AgentFullAccess to the authenticated Linux device dispatch
        # exception beside PersonalBrowserSession. Raw calls retain the receipt
        # gate and confined devices retain their live authorization check.
        "4026f0eb80d70917086b624f6bf0dd1f3680f0f577b51eefc23db3ff52d24cb4",
        # Adds the Dev HMR seam to call_from and call_from_device. It is gated on
        # cfg(all(debug_assertions, feature = "dev-hmr")), so release builds and
        # Linux admission compile exactly as the entry above. The device path
        # defers to call_from so one dev_hmr::admits_command check covers both.
        "476f3aa8980db94f14b06a17bc2ef267359a9d80793e6c93c4e775b304ffd627",
        # The authenticated device Caller initializes the new cancellation field to None.
        "5fb155e579f2ddd968f5e9faee75e52f6300656b9e79bf5e95c71bcae43fb83e",
        # Both device routes refuse print grant management. Isolated test
        # dispatch also keeps grant creation and revocation behind the receipt gate.
        "639480ccf39d05da3816a69f81228830902771c903bffcd5d69711bbe908f07d",
        # Socket sessions without a receipt get the Code Review pairing message
        # for ProjectTriage* commands instead of the generic receipt refusal.
        # Refusal only; nothing reaches dispatch that the receipt gate refused.
        "bf5082af8a56b85512f25a8933e8a892260477cdc0323cf2c8e91d00e1d7288e",
        # Both reviewer commands share the same unauthenticated socket refusal.
        "86e3eb575b399a9d4eb3b487b7d92b10b1f6d9ee8b562d28b26b35cd86d2f083",
        # ProjectTriageMerge joins that same unauthenticated socket refusal.
        # Refusal only; it is PROTECTED like its siblings, so the receipt gate
        # and paired-device admission are unchanged.
        "45aa405b5a9ffb173a5398f4e2b8bbc47c6bdbb7fb52e9d7dd5ec179394fdbb4",
        *NATIVE_PAIRED_ROUTES,
        *REVISION_ROUTES,
    }),
)


def prepare_source(source_root: Path, *, native_only: bool = False) -> dict:
    """Verify/carry the workaround and insert its real API regression test.

    All source compatibility checks happen in memory before the single write.
    Return enough provenance for the updater's build receipt. Repeated calls
    leave the staged source byte-identical.
    """
    command = Path(source_root) / COMMAND
    original = command.read_text()
    if "call_from_local_linux_cli" in original:
        for begin, end, accepted in NATIVE_REGIONS:
            digest = _digest(original[_one(original, begin):_one(original, end)])
            if digest not in accepted:
                raise CompatibilityError("Unsupported native Linux admission routing")
            if digest in NATIVE_PAIRED_ROUTES or digest in REVISION_ROUTES:
                regions, supported = ((REVISION_REGIONS, REVISION_COMMANDS) if digest in REVISION_ROUTES
                                      else (PAIRED_COMMAND_REGIONS, NATIVE_PAIRED_COMMANDS))
                command = tuple(
                    _digest(original[_one(original, left):_one(original, right)])
                    for left, right in regions
                )
                if command not in supported:
                    raise CompatibilityError("Unsupported paired device command decoder")
        for module in ("apex-host", "apex-daemon"):
            if not (Path(source_root) / "crates" / module / "src/maintenance.rs").is_file():
                raise CompatibilityError("Native maintenance implementation missing")
        return {"native_maintenance": True, "carried_hotfix": False, "test_added": False,
                "command_sha256": hashlib.sha256(original.encode()).hexdigest()}

    if native_only:
        raise CompatibilityError("Nightly requires native Linux admission and maintenance")

    text = original
    admission, device = _regions(text)
    carried = False
    has_admin = "is_room_admin" in text
    has_admit = "async fn admit(" in text
    if has_admin or has_admit:
        _fixed_shape(text)
    else:
        if _digest(admission) != OLD_ADMISSION or _digest(device) not in OLD_DEVICE:
            raise CompatibilityError("Unsupported release source: admission or phone routing changed")
        rewritten = admission.replace(PUBLIC_SIGNATURE, PUBLIC_SIGNATURE + ADMIT_HEADER, 1)
        gate = "        let needs_receipt = |command:&Command| -> Result<bool,String> {\n"
        _one(rewritten, gate)
        rewritten = rewritten.replace(gate, gate + "            if local_admin && command.is_room_admin() {return Ok(false);}\n", 1)
        # Replace only the already-verified Linux phone prefix. In particular,
        # keep v0.9.4's independently authorized device_folder_command branch.
        fallback = "return self.call_with_client_capability(command, capability).await;"
        _one(device, fallback)
        rewritten_device = device.replace(fallback, "return self.admit(command, capability, false).await;", 1)
        text = text.replace(admission, rewritten, 1).replace(device, rewritten_device, 1)
        anchor = '    /// Read a command from `{ "cmd", "args" }`.'
        _one(text, anchor)
        text = text.replace(anchor, ADMIN_METHOD + anchor, 1)
        _fixed_shape(text)
        carried = True

    test_asset = Path(__file__).with_name("vps-update-allow-test.rs").read_text()
    test_block = TEST_BEGIN + test_asset.rstrip() + "\n" + TEST_END
    test_added = TEST_NAME not in text and TEST_BEGIN not in text and TEST_END not in text
    if test_added:
        anchor = "#[cfg(test)]\nmod tests {\n"
        _one(text, anchor)
        text = text.replace(anchor, anchor + test_block, 1)
    elif (text.count(test_block) != 1 or text.count(f"fn {TEST_NAME}()") != 1
          or text.count(TEST_BEGIN) != 1 or text.count(TEST_END) != 1):
        raise CompatibilityError("Changed or partial updater regression test in staged source")
    if text != original:
        command.write_text(text)
    return {
        "carried_hotfix": carried,
        "test_added": test_added,
        "command_sha256": hashlib.sha256(text.encode()).hexdigest(),
    }
