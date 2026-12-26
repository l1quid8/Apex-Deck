#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/stat.h>
#include <bsm/libbsm.h>

// The kernel's audit token includes the PID version. Do not replace this with
// getpeereid + a PID lookup: that introduces a PID-reuse/exec race.
static SecCodeRef copy_peer(int fd, uint32_t *uid) {
    audit_token_t token;
    socklen_t size = sizeof(token);
    if (getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &size) != 0 || size != sizeof(token)) return NULL;
    *uid = audit_token_to_euid(token);
    NSData *data = [NSData dataWithBytes:&token length:sizeof(token)];
    NSDictionary *attributes = @{(__bridge NSString *)kSecGuestAttributeAudit: data};
    SecCodeRef code = NULL;
    if (SecCodeCopyGuestWithAttributes(NULL, (__bridge CFDictionaryRef)attributes, kSecCSDefaultFlags, &code) != errSecSuccess) return NULL;
    return code;
}

// The process as it runs now: its own signature, its flags and entitlements.
static BOOL check_running(SecCodeRef code, SecRequirementRef rule, NSString *previewExecutable) {
    OSStatus result = SecCodeCheckValidity(code, kSecCSDefaultFlags, rule);
    if (result == errSecSuccess) {
        CFDictionaryRef raw = NULL;
        result = SecCodeCopySigningInformation(code, kSecCSSigningInformation, &raw);
        if (result == errSecSuccess) {
            NSDictionary *info = CFBridgingRelease(raw);
            uint32_t flags = [info[(__bridge NSString *)kSecCodeInfoFlags] unsignedIntValue];
            NSDictionary *ent = info[(__bridge NSString *)kSecCodeInfoEntitlementsDict];
            if (previewExecutable) {
                NSURL *exe = info[(__bridge NSString *)kSecCodeInfoMainExecutable];
                if (![exe.path isEqualToString:previewExecutable]) result = errSecCSUnsigned;
            }
            if (!(flags & 0x10000) || (flags & 0x4)) result = errSecCSUnsigned; // runtime / get-task-allow
            for (NSString *name in @[@"com.apple.security.get-task-allow", @"com.apple.security.cs.disable-library-validation", @"com.apple.security.cs.allow-dyld-environment-variables", @"com.apple.security.cs.allow-unsigned-executable-memory"]) {
                if ([ent[name] boolValue]) result = errSecCSUnsigned;
            }
        }
    }
    return result == errSecSuccess;
}

// Its files on disk, every byte of them: the program and all it was sealed with.
static BOOL check_sealed(SecCodeRef code, SecRequirementRef rule) {
    SecStaticCodeRef disk = NULL;
    OSStatus result = SecCodeCopyStaticCode(code, kSecCSDefaultFlags, &disk);
    if (result == errSecSuccess) result = SecStaticCodeCheckValidity(disk, kSecCSStrictValidate | kSecCSCheckAllArchitectures, rule);
    if (disk) CFRelease(disk);
    return result == errSecSuccess;
}

static NSString *copy_path(SecCodeRef code) {
    CFURLRef url = NULL;
    if (SecCodeCopyPath(code, kSecCSDefaultFlags, &url) != errSecSuccess) return nil;
    return [(NSURL *)CFBridgingRelease(url) path];
}

// A pinned executable must not load its sealed resources from a tree
// that the worker can replace after validation. Production installation
// copies the UI below the root-owned broker directory, not ~/Downloads.
static BOOL check_protected(SecCodeRef code) {
    NSString *path = copy_path(code);
    if (path.length == 0) return NO;
    while (path.length > 0) {
        struct stat st;
        if (lstat(path.fileSystemRepresentation, &st) != 0 || S_ISLNK(st.st_mode) || st.st_uid != 0 || (st.st_mode & 0022)) return NO;
        if ([path isEqualToString:@"/"]) break;
        path = [path stringByDeletingLastPathComponent];
    }
    return YES;
}

static SecRequirementRef copy_rule(const char *requirement) {
    SecRequirementRef rule = NULL;
    if (SecRequirementCreateWithString((__bridge CFStringRef)[NSString stringWithUTF8String:requirement], kSecCSDefaultFlags, &rule) != errSecSuccess) return NULL;
    return rule;
}

// The broker asks these one by one (src/macos_peer.rs), all of one SecCode, so
// that a connection resolves its peer once however many pins it is held against.
void *apex_provenance_peer_copy(int fd, uint32_t *uid) {
    @autoreleasepool { return (void *)copy_peer(fd, uid); }
}
void apex_provenance_peer_release(void *code) {
    if (code) CFRelease((SecCodeRef)code);
}
int apex_provenance_peer_running(void *code, const char *requirement) {
    @autoreleasepool {
        SecRequirementRef rule = copy_rule(requirement);
        if (!rule) return 0;
        BOOL valid = check_running((SecCodeRef)code, rule, nil);
        CFRelease(rule);
        return valid;
    }
}
int apex_provenance_peer_sealed(void *code, const char *requirement) {
    @autoreleasepool {
        SecRequirementRef rule = copy_rule(requirement);
        if (!rule) return 0;
        BOOL valid = check_sealed((SecCodeRef)code, rule);
        CFRelease(rule);
        return valid;
    }
}
int apex_provenance_peer_protected(void *code) {
    @autoreleasepool { return check_protected((SecCodeRef)code); }
}
// The bundle for an app, the file for a lone program: all that check_sealed reads.
int apex_provenance_peer_path(void *code, char *path, size_t size) {
    @autoreleasepool {
        NSString *found = copy_path((SecCodeRef)code);
        return found.length > 0 && [found getFileSystemRepresentation:path maxLength:size];
    }
}

#if APEXDRIVER_PREVIEW
// The broker always requires a root-protected path. Only this separate,
// control-free Preview endpoint accepts the signed app in /Applications.
static int check_peer(int fd, const char *requirement, uint32_t *uid, NSString *previewExecutable) {
    @autoreleasepool {
        SecCodeRef code = copy_peer(fd, uid);
        if (!code) return 0;
        SecRequirementRef rule = copy_rule(requirement);
        BOOL valid = rule && check_running(code, rule, previewExecutable) && check_sealed(code, rule)
            && (previewExecutable || check_protected(code));
        if (rule) CFRelease(rule);
        CFRelease(code);
        return valid;
    }
}

#if APEXDRIVER_DEV
// Debug builds only (build.rs). The dev pair in place of the installed one, never beside it:
// ApexDriver Dev from this daemon's own checkout, and the dev helper. Both still need the
// Developer ID signature; only the folders differ, and Rust passes the exact file.
int apex_driver_dev_peer(int fd, int helper, const char *executable) {
    struct stat console;
    uint32_t uid = UINT32_MAX;
    if (stat("/dev/console", &console) || console.st_uid != geteuid() || !geteuid()) return 0;
    const char *rule = helper
        ? "anchor apple generic and identifier \"dev.apexdeck.unified-computer-use.dev\" and certificate leaf[subject.OU] = \"75N5HW62JH\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
        : "anchor apple generic and identifier \"dev.apexdeck.driver.dev\" and certificate leaf[subject.OU] = \"75N5HW62JH\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and info[ApexDriverPreview] = \"1\"";
    NSString *path = executable ? [NSString stringWithUTF8String:executable] : nil;
    return path.length > 0 && check_peer(fd, rule, &uid, path) && uid == geteuid();
}
#else
int apex_driver_preview_peer(int fd, int helper) {
    struct stat console;
    uint32_t uid = UINT32_MAX;
    if (stat("/dev/console", &console) || console.st_uid != geteuid() || !geteuid()) return 0;
    const char *rule = helper
        ? "anchor apple generic and identifier \"dev.apexdeck.unified-computer-use\" and certificate leaf[subject.OU] = \"75N5HW62JH\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
        : "anchor apple generic and identifier \"dev.apexdeck.driver\" and certificate leaf[subject.OU] = \"75N5HW62JH\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and info[ApexDriverPreview] = \"1\"";
    return check_peer(fd, rule, &uid, helper ? nil : @"/Applications/ApexDriver.app/Contents/MacOS/ApexDriverApp")
        && uid == geteuid();
}
#endif
#endif
