// How long the checks in crates/apex-provenance/native/peer.m take on one signed program.
#import <Foundation/Foundation.h>
#import <Security/Security.h>
static double ms(void) { return CFAbsoluteTimeGetCurrent() * 1000; }
int main(int argc, char **argv) { @autoreleasepool {
  pid_t pid = atoi(argv[1]); double t0;
  for (int round = 0; round < 4; round++) {
    NSDictionary *a = @{(__bridge NSString *)kSecGuestAttributePid: @(pid)}; SecCodeRef code = NULL; SecStaticCodeRef disk = NULL; SecRequirementRef good = NULL, bad = NULL;
    SecRequirementCreateWithString(CFSTR("anchor apple generic"), 0, &good);
    SecRequirementCreateWithString(CFSTR("anchor apple generic and cdhash H\"0000000000000000000000000000000000000000\""), 0, &bad);
    OSStatus s0 = SecCodeCopyGuestWithAttributes(NULL, (__bridge CFDictionaryRef)a, 0, &code);
    t0 = ms(); OSStatus s1 = SecCodeCheckValidity(code, 0, bad); double rejected = ms() - t0;
    t0 = ms(); OSStatus s2 = SecCodeCheckValidity(code, 0, good); double accepted = ms() - t0;
    SecCodeCopyStaticCode(code, 0, &disk);
    t0 = ms(); OSStatus s3 = SecStaticCodeCheckValidity(disk, kSecCSStrictValidate | kSecCSCheckAllArchitectures, good); double onDisk = ms() - t0;
    SecCodeRef fresh = NULL; SecCodeCopyGuestWithAttributes(NULL, (__bridge CFDictionaryRef)a, 0, &fresh);
    t0 = ms(); SecCodeCheckValidity(fresh, 0, good); double freshOne = ms() - t0;
    CFURLRef url = NULL; SecCodeCopyPath(code, 0, &url);
    unsigned long long size = [[[NSFileManager defaultManager] attributesOfItemAtPath:[(__bridge NSURL *)url path] error:nil] fileSize];
    printf("PEER %d/%d/%d/%d size %.0f MB: wrong hash %.1f ms, right %.1f ms, fresh object %.1f ms, on-disk strict %.1f ms\n", (int)s0, (int)s1, (int)s2, (int)s3, size / 1e6, rejected, accepted, freshOne, onDisk);
  } } return 0; }
