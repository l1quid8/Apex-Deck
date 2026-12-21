//! The Android side of the bridge: JNI exports over the same calls as the C
//! ABI, for this Kotlin class (`libapex_remote.so`):
//!
//! ```kotlin
//! package dev.apexdeck.remote
//!
//! object ApexRemoteNative {
//!     init { System.loadLibrary("apex_remote") }
//!     /** Called on a Rust thread with one event as JSON. Must not call back in. */
//!     fun interface Listener { fun onEvent(json: String) }
//!     @JvmStatic external fun nativeInit(listener: Listener): Boolean
//!     @JvmStatic external fun nativeEndpointId(key: ByteArray): String
//!     /** Blocks; call off the main thread. */
//!     @JvmStatic external fun nativeSetMode(key: ByteArray, mode: String): String
//!     @JvmStatic external fun nativeCall(json: String): String
//!     /** Blocks until every task has ended; call off the main thread. */
//!     @JvmStatic external fun nativeShutdown()
//! }
//! ```
//!
//! Every returned string is JSON, `{"ok":...}` or `{"error":"..."}`, exactly
//! as from the C functions; Rust's copy is freed here. Keys come in as 32-byte
//! arrays and every copy made here is zeroized. A Java exception from the
//! listener is logged and cleared so it never crosses back into Rust, and a
//! Rust panic never crosses into the JVM.
use crate::{apex_remote_call, apex_remote_endpoint_id, apex_remote_set_mode, apex_remote_shutdown, apex_remote_string_free, register, Sink};
use jni::{
    objects::{GlobalRef, JByteArray, JClass, JObject, JString, JValue},
    sys::{jboolean, jstring, JNI_FALSE, JNI_TRUE},
    JNIEnv, JavaVM,
};
use std::{
    ffi::{c_char, CStr, CString},
    panic::{catch_unwind, AssertUnwindSafe},
    sync::Arc,
};
use zeroize::Zeroizing;

const KEY_LEN: usize = 32;

/// The Kotlin listener, held for the bridge's lifetime.
struct Listener {
    vm: JavaVM,
    target: GlobalRef,
}

impl Listener {
    /// Hand one event to `Listener.onEvent`. Runtime threads are attached
    /// once, as daemons, so they never hold up the JVM's exit; each call's
    /// local references are freed by its own frame.
    fn send(&self, event: &str) {
        let Ok(mut env) = self.vm.attach_current_thread_as_daemon() else {
            return;
        };
        let _ = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
            let text = env.new_string(event)?;
            env.call_method(self.target.as_obj(), "onEvent", "(Ljava/lang/String;)V", &[JValue::Object(&text)])?;
            Ok(())
        });
        clear(&mut env);
    }
}

/// Log and clear a pending Java exception, if any.
fn clear(env: &mut JNIEnv) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
}

fn error(message: &str) -> String {
    serde_json::json!({ "error": message }).to_string()
}

/// Take a string returned by an `apex_remote_*` call, freeing Rust's copy.
///
/// # Safety
/// `ptr` is null or came from an `apex_remote_*` call and hasn't been freed.
unsafe fn take(ptr: *mut c_char) -> String {
    if ptr.is_null() {
        return error("the remote bridge didn't answer");
    }
    let text = CStr::from_ptr(ptr).to_string_lossy().into_owned();
    apex_remote_string_free(ptr);
    text
}

/// The 32-byte key from a Java array, in memory that's wiped on drop.
fn key(env: &mut JNIEnv, key: &JByteArray) -> Result<Zeroizing<Vec<u8>>, String> {
    if key.is_null() {
        return Err("missing key".into());
    }
    let bytes = Zeroizing::new(env.convert_byte_array(key).map_err(|_| "the key couldn't be read".to_string())?);
    if bytes.len() != KEY_LEN {
        return Err("the key must be 32 bytes".into());
    }
    Ok(bytes)
}

/// A Java string as a C string for the C ABI.
fn text(env: &mut JNIEnv, s: &JString, what: &str) -> Result<CString, String> {
    if s.is_null() {
        return Err(format!("missing {what}"));
    }
    let s: String = env.get_string(s).map_err(|_| format!("{what} couldn't be read"))?.into();
    CString::new(s).map_err(|_| format!("{what} contains a NUL"))
}

/// Run `f`, turning a panic into an error, and return its JSON as a Java
/// string (null only if the JVM is out of memory).
fn answer(env: &mut JNIEnv, f: impl FnOnce(&mut JNIEnv) -> String) -> jstring {
    let json = catch_unwind(AssertUnwindSafe(|| f(env))).unwrap_or_else(|_| error("the remote bridge failed"));
    clear(env);
    match env.new_string(json) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Register the listener. False if one is already registered (call
/// `nativeShutdown` first).
#[no_mangle]
pub extern "system" fn Java_dev_apexdeck_remote_ApexRemoteNative_nativeInit(mut env: JNIEnv, _class: JClass, listener: JObject) -> jboolean {
    let registered = catch_unwind(AssertUnwindSafe(|| {
        if listener.is_null() {
            return false;
        }
        let (Ok(vm), Ok(target)) = (env.get_java_vm(), env.new_global_ref(&listener)) else {
            return false;
        };
        let listener = Listener { vm, target };
        let sink: Sink = Arc::new(move |event: &str| listener.send(event));
        register(sink)
    }))
    .unwrap_or(false);
    clear(&mut env);
    if registered {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

/// `{"ok":"<endpoint id>"}` for a 32-byte key.
#[no_mangle]
pub extern "system" fn Java_dev_apexdeck_remote_ApexRemoteNative_nativeEndpointId(mut env: JNIEnv, _class: JClass, k: JByteArray) -> jstring {
    answer(&mut env, |env| match key(env, &k) {
        // SAFETY: `bytes` holds 32 bytes; the result is taken once.
        Ok(bytes) => unsafe { take(apex_remote_endpoint_id(bytes.as_ptr())) },
        Err(e) => error(&e),
    })
}

/// Close everything and bind for `mode` ("automatic" or "direct").
/// Blocks; call off the main thread.
#[no_mangle]
pub extern "system" fn Java_dev_apexdeck_remote_ApexRemoteNative_nativeSetMode(mut env: JNIEnv, _class: JClass, k: JByteArray, mode: JString) -> jstring {
    answer(&mut env, |env| {
        let bytes = match key(env, &k) {
            Ok(b) => b,
            Err(e) => return error(&e),
        };
        let mode = match text(env, &mode, "mode") {
            Ok(m) => m,
            Err(e) => return error(&e),
        };
        // SAFETY: 32 bytes and a NUL-terminated string; the result is taken once.
        unsafe { take(apex_remote_set_mode(bytes.as_ptr(), mode.as_ptr())) }
    })
}

/// `{"op":"connect"|"send"|"close"|"pair"|"pairCancel", ...}`. Never waits
/// on the network.
#[no_mangle]
pub extern "system" fn Java_dev_apexdeck_remote_ApexRemoteNative_nativeCall(mut env: JNIEnv, _class: JClass, json: JString) -> jstring {
    answer(&mut env, |env| match text(env, &json, "input") {
        // SAFETY: a NUL-terminated string; the result is taken once.
        Ok(input) => unsafe { take(apex_remote_call(input.as_ptr())) },
        Err(e) => error(&e),
    })
}

/// Close everything, wait for every task and drop the listener. No event
/// arrives after this returns. Blocks; call off the main thread.
#[no_mangle]
pub extern "system" fn Java_dev_apexdeck_remote_ApexRemoteNative_nativeShutdown(mut env: JNIEnv, _class: JClass) {
    let _ = catch_unwind(|| apex_remote_shutdown());
    clear(&mut env);
}
