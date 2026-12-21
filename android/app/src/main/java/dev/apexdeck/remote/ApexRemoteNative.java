package dev.apexdeck.remote;

/**
 * The JNI face of the Rust bridge in crates/iroh-mobile (src/android.rs).
 *
 * Every call returns the same JSON the iPhone's C functions return,
 * {"ok":...} or {"error":"..."}. `nativeSetMode` and `nativeShutdown` block, so
 * they run off the main thread. The listener's `onEvent` is called from a Rust
 * thread with one event as JSON, so it must not call back into the bridge.
 *
 * The library is loaded here so the plugin has one owner for it.
 */
public final class ApexRemoteNative {

    static {
        System.loadLibrary("apex_remote");
    }

    /** One event from Rust, as JSON. Called on a Rust thread. */
    public interface Listener {
        void onEvent(String json);
    }

    private ApexRemoteNative() {}

    /** Registers the listener. False if one is already registered. */
    public static native boolean nativeInit(Listener listener);

    /** {"ok":"<endpoint id>"} for a 32-byte key. */
    public static native String nativeEndpointId(byte[] key);

    /** Closes everything and binds for "automatic" or "direct". Blocks. */
    public static native String nativeSetMode(byte[] key, String mode);

    /** {"op":"connect"|"send"|"close"|"pair"|"pairCancel", ...}. Never waits. */
    public static native String nativeCall(String input);

    /** Closes everything and waits for every task. Blocks. */
    public static native void nativeShutdown();
}
