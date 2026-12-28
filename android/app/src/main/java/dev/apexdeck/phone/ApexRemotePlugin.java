package dev.apexdeck.phone;

import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;

import com.getcapacitor.JSArray;
import com.getcapacitor.JSObject;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.CapacitorPlugin;

import dev.apexdeck.remote.ApexRemoteNative;

import org.json.JSONArray;
import org.json.JSONObject;

import java.security.KeyStore;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.FutureTask;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * The Android face of ApexRemote: a thin Capacitor layer over the Rust bridge
 * in crates/iroh-mobile (src/android.rs). The endpoint key is kept in
 * EncryptedSharedPreferences-equivalent storage: a Keystore-held AES key seals
 * it, and JavaScript never sees it. Every Rust event is forwarded to
 * JavaScript as an "event" notification.
 *
 * Mirrors iphone/ApexRemote/Sources/ApexRemote/ApexRemotePlugin.swift.
 */
@CapacitorPlugin(name = "ApexRemote")
public class ApexRemotePlugin extends Plugin implements ApexRemoteNative.Listener {

    private static final String KEYSTORE = "AndroidKeyStore";
    private static final String KEY_ALIAS = "dev.apexdeck.remote.identity.seal";
    private static final String PREFS = "dev.apexdeck.remote";
    private static final String PREF_SEALED = "endpoint-key";
    private static final int SIZE = 32;
    private static final int GCM_TAG_BITS = 128;

    // The Rust bridge (crates/iroh-mobile) is reached through ApexRemoteNative,
    // which loads libapex_remote.so.

    private final Object keyLock = new Object();

    // Rust's bridge is process-wide, but a plugin instance belongs to one
    // activity. Registration and teardown therefore both run on one shared
    // thread, and the instance that started the bridge (owner) is remembered,
    // so a recreated activity can't start the bridge before the previous
    // activity's shutdown has finished, and a late teardown can't stop a
    // newer instance's bridge.
    private static final ExecutorService NATIVE = Executors.newSingleThreadExecutor(runnable -> {
        Thread thread = new Thread(runnable, "apex-remote-native");
        thread.setDaemon(true);
        return thread;
    });
    private static final Object nativeLock = new Object();
    private static boolean registered;
    /** The plugin instance the running bridge belongs to; null while stopped. */
    private static Object owner;
    private volatile boolean destroyed;

    // ---- Lifecycle ---------------------------------------------------------

    @Override
    public void load() {
        // Queued, not run inline: an older instance's teardown may still be
        // waiting on the shared thread, and it has to go first. Any call that
        // arrives meanwhile waits for this through ensureRegistered().
        NATIVE.execute(() -> {
            synchronized (nativeLock) {
                if (destroyed) return;
                if (!registered) register();
            }
        });
    }

    @Override
    protected void handleOnDestroy() {
        // Set on this thread, before anything else, so a shutdown() still running
        // elsewhere can't start the bridge back up after the plugin is gone. The
        // teardown itself is queued off the main thread: Rust waits for every
        // task and endpoint to close, which can take a while.
        destroyed = true;
        NATIVE.execute(this::shutdownNative);
        super.handleOnDestroy();
    }

    /**
     * Runs on the shared thread. Only the instance that started the bridge may
     * stop it: if a newer instance has already registered, the late teardown of
     * an older activity leaves the newer bridge alone.
     */
    private void shutdownNative() {
        synchronized (nativeLock) {
            if (owner != this) return;
            owner = null;
            if (!registered) return;
            registered = false;
            ApexRemoteNative.nativeShutdown();
        }
    }

    /** Starts the bridge for this instance. The caller holds nativeLock. */
    private boolean register() {
        if (!ApexRemoteNative.nativeInit(this)) return false;
        registered = true;
        owner = this;
        return true;
    }

    /**
     * Starts the bridge again after a shutdown, on the shared thread so it runs
     * after any queued teardown; false once the plugin is gone or init fails.
     */
    private boolean ensureRegistered() {
        FutureTask<Boolean> task = new FutureTask<>(() -> {
            synchronized (nativeLock) {
                if (destroyed) return false;
                if (registered) return owner == this;
                return register();
            }
        });
        NATIVE.execute(task);
        try {
            return task.get();
        } catch (Exception e) {
            return false;
        }
    }

    /** Called from Rust on a Rust thread; Capacitor wants notifications on the bridge thread. */
    @Override
    public void onEvent(final String json) {
        final JSObject event;
        try {
            event = JSObject.fromJSONObject(new JSONObject(json));
        } catch (Exception e) {
            return;
        }
        getBridge().executeOnMainThread(() -> notifyListeners("event", event));
    }

    // ---- Calls -------------------------------------------------------------

    /** {endpointId}, creating the key on first use. */
    @PluginMethod
    public void identity(PluginCall call) {
        new Thread(() -> {
            try {
                String id = requireOkString(ApexRemoteNative.nativeEndpointId(loadKey()));
                JSObject out = new JSObject();
                out.put("endpointId", id);
                call.resolve(out);
            } catch (Exception e) {
                call.reject(message(e));
            }
        }, "apex-remote-identity").start();
    }

    /** {mode: "automatic" | "direct"} -> {endpointId}. Closes every connection and binds again. */
    @PluginMethod
    public void setMode(PluginCall call) {
        String mode = call.getString("mode");
        if (!"automatic".equals(mode) && !"direct".equals(mode)) {
            call.reject("mode must be \"automatic\" or \"direct\"");
            return;
        }
        new Thread(() -> {
            try {
                if (!ensureRegistered()) {
                    call.reject("The remote bridge isn't running.");
                    return;
                }
                String id = requireOkString(ApexRemoteNative.nativeSetMode(loadKey(), mode));
                JSObject out = new JSObject();
                out.put("endpointId", id);
                call.resolve(out);
            } catch (Exception e) {
                call.reject(message(e));
            }
        }, "apex-remote-mode").start();
    }

    /** {hostEndpointId, addrs} -> {handle}, before any dialing. */
    @PluginMethod
    public void connect(PluginCall call) {
        String host = call.getString("hostEndpointId");
        if (host == null) {
            call.reject("hostEndpointId is required");
            return;
        }
        JSArray raw = call.getArray("addrs", new JSArray());
        JSONArray addrs = new JSONArray();
        java.util.List<Object> items;
        try {
            items = raw.toList();
        } catch (Exception e) {
            call.reject("addrs must be a list of strings");
            return;
        }
        for (Object a : items) {
            if (!(a instanceof String)) {
                call.reject("addrs must be a list of strings");
                return;
            }
            addrs.put(a);
        }
        JSONObject input = new JSONObject();
        try {
            input.put("op", "connect").put("hostEndpointId", host).put("addrs", addrs);
            String relay = call.getString("relay");
            if (relay != null) input.put("relay", relay);
        } catch (Exception e) {
            call.reject(message(e));
            return;
        }
        forward(call, input);
    }

    /** {handle, line} -> {}; rejects when the outbound queue is full. */
    @PluginMethod
    public void send(PluginCall call) {
        Long handle = handle(call);
        if (handle == null) return;
        String line = call.getString("line");
        if (line == null) {
            call.reject("line is required");
            return;
        }
        JSONObject input = new JSONObject();
        try {
            input.put("op", "send").put("handle", handle).put("line", line);
        } catch (Exception e) {
            call.reject(message(e));
            return;
        }
        forward(call, input);
    }

    /** {handle} -> {}. The handle gets one final "closed" event. */
    @PluginMethod
    public void close(PluginCall call) {
        cancel(call, "close");
    }

    /** {link, label?} -> {handle}, before any dialing. */
    @PluginMethod
    public void pair(PluginCall call) {
        String link = call.getString("link");
        if (link == null) {
            call.reject("link is required");
            return;
        }
        JSONObject input = new JSONObject();
        try {
            input.put("op", "pair").put("link", link);
            String label = call.getString("label");
            if (label != null) input.put("label", label);
            if (Boolean.TRUE.equals(call.getBoolean("allowCustomRelay", false))) {
                input.put("allowCustomRelay", true);
            }
        } catch (Exception e) {
            call.reject(message(e));
            return;
        }
        forward(call, input);
    }

    /** {handle} -> {}. The handle gets one final "closed" event. */
    @PluginMethod
    public void pairCancel(PluginCall call) {
        cancel(call, "pairCancel");
    }

    /**
     * Closes every connection and pairing, waits for them to end, then starts
     * again. Teardown and restart are one queued step, so a late run can't stop
     * a newer instance's bridge, and the instance it would leave behind is
     * checked before answering.
     */
    @PluginMethod
    public void shutdown(PluginCall call) {
        new Thread(() -> {
            FutureTask<Boolean> task = new FutureTask<>(() -> {
                synchronized (nativeLock) {
                    if (destroyed) return false;
                    shutdownNative();
                    // A newer instance may already own the bridge; then it is up,
                    // but this instance is only up if it is the owner.
                    return registered ? owner == this : register();
                }
            });
            NATIVE.execute(task);
            boolean ok;
            try {
                ok = task.get();
            } catch (Exception e) {
                call.reject(message(e));
                return;
            }
            if (ok) call.resolve();
            else call.reject("The remote bridge isn't running.");
        }, "apex-remote-shutdown").start();
    }

    // ---- Helpers -----------------------------------------------------------

    private void cancel(PluginCall call, String op) {
        Long handle = handle(call);
        if (handle == null) return;
        JSONObject input = new JSONObject();
        try {
            input.put("op", op).put("handle", handle);
        } catch (Exception e) {
            call.reject(message(e));
            return;
        }
        forward(call, input);
    }

    private Long handle(PluginCall call) {
        Integer number = call.getInt("handle");
        if (number == null || number < 0) {
            call.reject("handle is required");
            return null;
        }
        return number.longValue();
    }

    /** Passes input to the bridge (never waits on the network) and resolves its "ok" object. */
    private void forward(PluginCall call, JSONObject input) {
        String reply;
        try {
            reply = ApexRemoteNative.nativeCall(input.toString());
        } catch (Exception e) {
            call.reject(message(e));
            return;
        }
        try {
            JSObject ok = requireOk(reply);
            call.resolve(ok);
        } catch (Exception e) {
            call.reject(message(e));
        }
    }

    /** Parses {ok:...} or {error:...} and returns the `ok` value; throws the error text. */
    private static Object requireOkValue(String reply) throws Exception {
        if (reply == null) throw new IllegalStateException("The remote bridge didn't answer.");
        JSONObject value = new JSONObject(reply);
        String error = value.optString("error", null);
        if (error != null) throw new IllegalStateException(error);
        if (!value.has("ok")) throw new IllegalStateException("The remote bridge gave an unreadable answer.");
        return value.get("ok");
    }

    /** identity/setMode answer with the endpoint ID as a bare string. */
    private static String requireOkString(String reply) throws Exception {
        Object ok = requireOkValue(reply);
        if (ok instanceof String) return (String) ok;
        throw new IllegalStateException("The remote bridge gave an unreadable answer.");
    }

    /** connect/send/close/pair answer with an object (often empty). */
    private static JSObject requireOk(String reply) throws Exception {
        Object ok = requireOkValue(reply);
        return ok instanceof JSONObject ? JSObject.fromJSONObject((JSONObject) ok) : new JSObject();
    }

    private static String message(Exception e) {
        String m = e.getMessage();
        return m == null || m.isEmpty() ? "The remote bridge failed." : m;
    }

    // ---- Endpoint key ------------------------------------------------------

    /** 32 random bytes: read from sealed prefs, or created and sealed on first use. */
    private byte[] loadKey() throws Exception {
        synchronized (keyLock) {
            SharedPreferences prefs = getContext().getSharedPreferences(PREFS, Context.MODE_PRIVATE);
            String sealed = prefs.getString(PREF_SEALED, null);
            if (sealed != null) {
                byte[] packed = Base64.decode(sealed, Base64.NO_WRAP);
                if (packed.length != SIZE + 12 + GCM_TAG_BITS / 8) {
                    throw new IllegalStateException("The saved remote identity is damaged.");
                }
                Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(Cipher.DECRYPT_MODE, sealKey(),
                        new GCMParameterSpec(GCM_TAG_BITS, packed, 0, 12));
                return cipher.doFinal(packed, 12, packed.length - 12);
            }
            byte[] key = new byte[SIZE];
            new SecureRandom().nextBytes(key);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            // The Keystore picks the IV when encrypting (a supplied one is refused),
            // so it is read back afterwards and stored in front of the ciphertext.
            cipher.init(Cipher.ENCRYPT_MODE, sealKey());
            byte[] body = cipher.doFinal(key);
            byte[] iv = cipher.getIV();
            if (iv == null || iv.length != 12) {
                throw new IllegalStateException("The saved remote identity couldn't be sealed.");
            }
            byte[] packed = new byte[iv.length + body.length];
            System.arraycopy(iv, 0, packed, 0, iv.length);
            System.arraycopy(body, 0, packed, iv.length, body.length);
            prefs.edit().putString(PREF_SEALED, Base64.encodeToString(packed, Base64.NO_WRAP)).apply();
            Arrays.fill(packed, (byte) 0);
            return key;
        }
    }

    private SecretKey sealKey() throws Exception {
        KeyStore store = KeyStore.getInstance(KEYSTORE);
        store.load(null);
        if (!store.containsAlias(KEY_ALIAS)) {
            KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE);
            generator.init(new KeyGenParameterSpec.Builder(KEY_ALIAS,
                    KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .build());
            generator.generateKey();
        }
        return (SecretKey) store.getKey(KEY_ALIAS, null);
    }
}
