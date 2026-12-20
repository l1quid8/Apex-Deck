//! The Android JNI face of this crate.
//!
//! The iPhone reaches the bridge through the C ABI in `lib.rs`. Android's
//! Kotlin plugin needs the same calls under JNI names, plus an event callback
//! that hops from the Rust thread onto the JVM. Everything here is a thin
//! shim over the C functions, so both platforms run one tested bridge.
#![cfg(target_os = "android")]

use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JString};
use jni::sys::{jboolean, jstring, JNI_FALSE, JNI_TRUE};
use jni::{JNIEnv, JavaVM};
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::Mutex;

use crate::{
    apex_remote_call, apex_remote_endpoint_id, apex_remote_init, apex_remote_set_mode, apex_remote_shutdown,
    apex_remote_string_free,
};

/// What Rust holds from `nativeInit` until `nativeShutdown`: the JVM and the
/// plugin object to deliver events to. Leaked as a raw pointer for that span.
struct Ctx {
    vm: JavaVM,
    plugin: GlobalRef,
}

static CTX: Mutex<Option<usize>> = Mutex::new(None);

/// The C callback. Rust calls this from its own threads, so the thread is
/// attached to the JVM first and detached again after the call.
///
/// Safe `extern "C" fn` on purpose: `EventCallback` in `lib.rs` is a plain fn
/// pointer, so the pointer checks happen inside an `unsafe` block here.
extern "C" fn on_event(ctx: *mut c_void, event: *const c_char) {
    if ctx.is_null() || event.is_null() {
        return;
    }
    unsafe {
        let ctx = &*(ctx as *const Ctx);
        let Ok(text) = CStr::from_ptr(event).to_str() else { return };
        let Ok(mut env) = ctx.vm.attach_current_thread() else { return };
        let Ok(json) = env.new_string(text) else { return };
        let _ = env.call_method(ctx.plugin.as_obj(), "onEvent", "(Ljava/lang/String;)V", &[(&json).into()]);
        // The attach is pooled; detaching keeps the pool from growing per event.
        let _ = ctx.vm.detach_current_thread();
    }
}

/// Takes ownership of a bridge string: frees it and returns it as a Java string.
unsafe fn take(env: &mut JNIEnv, output: *mut c_char) -> jstring {
    if output.is_null() {
        return std::ptr::null_mut();
    }
    let text = CStr::from_ptr(output).to_string_lossy().into_owned();
    apex_remote_string_free(output);
    match env.new_string(text) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Reads a 32-byte key array. `None` when the array is the wrong size.
unsafe fn key_bytes(env: &mut JNIEnv, key: &JByteArray) -> Option<[u8; 32]> {
    let bytes = env.convert_byte_array(key).ok()?;
    let mut out = [0u8; 32];
    if bytes.len() != 32 {
        return None;
    }
    out.copy_from_slice(&bytes);
    Some(out)
}

#[no_mangle]
pub extern "system" fn Java_dev_apexdeck_phone_ApexRemotePlugin_nativeInit(
    env: JNIEnv,
    _class: JClass,
    plugin: JObject,
) -> jboolean {
    let (Ok(vm), Ok(global)) = (env.get_java_vm(), env.new_global_ref(plugin)) else {
        return JNI_FALSE;
    };
    let ctx = Box::into_raw(Box::new(Ctx { vm, plugin: global }));
    // Registered once per process; a second registration hands the pointer back.
    if !apex_remote_init(on_event, ctx as *mut c_void) {
        // Registration failed, so nothing else holds the context.
        unsafe { drop(Box::from_raw(ctx)) };
        return JNI_FALSE;
    }
    *CTX.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx as usize);
    JNI_TRUE
}

#[no_mangle]
pub extern "system" fn Java_dev_apexdeck_phone_ApexRemotePlugin_nativeEndpointId(
    mut env: JNIEnv,
    _class: JClass,
    key: JByteArray,
) -> jstring {
    unsafe {
        let Some(key) = key_bytes(&mut env, &key) else { return std::ptr::null_mut() };
        take(&mut env, apex_remote_endpoint_id(key.as_ptr()))
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_apexdeck_phone_ApexRemotePlugin_nativeSetMode(
    mut env: JNIEnv,
    _class: JClass,
    key: JByteArray,
    mode: JString,
) -> jstring {
    unsafe {
        let Some(key) = key_bytes(&mut env, &key) else { return std::ptr::null_mut() };
        let Ok(mode) = env.get_string(&mode) else { return std::ptr::null_mut() };
        let Ok(mode) = CString::new(mode.to_string_lossy().as_bytes()) else { return std::ptr::null_mut() };
        take(&mut env, apex_remote_set_mode(key.as_ptr(), mode.as_ptr()))
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_apexdeck_phone_ApexRemotePlugin_nativeCall(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    unsafe {
        let Ok(input) = env.get_string(&input) else { return std::ptr::null_mut() };
        let Ok(input) = CString::new(input.to_string_lossy().as_bytes()) else { return std::ptr::null_mut() };
        take(&mut env, apex_remote_call(input.as_ptr()))
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_apexdeck_phone_ApexRemotePlugin_nativeShutdown(_env: JNIEnv, _class: JClass) {
    apex_remote_shutdown();
    // Safe now: shutdown has ended every task, so no callback is in flight.
    if let Some(ptr) = CTX.lock().unwrap_or_else(|e| e.into_inner()).take() {
        unsafe { drop(Box::from_raw(ptr as *mut Ctx)) };
    }
}
