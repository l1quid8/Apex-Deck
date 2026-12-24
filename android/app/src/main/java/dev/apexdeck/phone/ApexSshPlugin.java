package dev.apexdeck.phone;

import android.content.SharedPreferences;
import android.security.keystore.KeyPermanentlyInvalidatedException;

import androidx.fragment.app.FragmentActivity;

import com.getcapacitor.JSObject;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.CapacitorPlugin;

import net.schmizz.sshj.SSHClient;
import net.schmizz.sshj.common.Buffer;
import net.schmizz.sshj.common.KeyType;
import net.schmizz.sshj.connection.channel.direct.Session;
import net.schmizz.sshj.transport.verification.HostKeyVerifier;
import net.schmizz.sshj.userauth.keyprovider.KeyProvider;
import net.schmizz.sshj.userauth.keyprovider.OpenSSHKeyFile;
import net.schmizz.sshj.userauth.password.PasswordFinder;
import net.schmizz.sshj.userauth.password.Resource;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.StringReader;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.PublicKey;
import java.util.Base64;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

import javax.crypto.Cipher;

/**
 * SSH sessions and device-lock-protected saved sign-ins.
 *
 * Mirrors iphone/ApexRemote/Sources/ApexRemote/ApexSshPlugin.swift: the same
 * call names, the same failure stages ("reach", "signin", "key"), and the
 * same host-key trust rule (a changed key is reported with the fingerprints
 * seen, and the person decides).
 */
@CapacitorPlugin(name = "ApexSsh")
public class ApexSshPlugin extends Plugin {

    private static final String PREFS = "dev.apexdeck.ssh";
    private static final int CONNECT_TIMEOUT_MS = 20_000;
    private static final int SOCKET_TIMEOUT_MS = 30_000;
    private static final long READER_JOIN_TIMEOUT_MS = 2_000L;

    private final ExecutorService work = Executors.newCachedThreadPool();
    private final ScheduledExecutorService timers = Executors.newSingleThreadScheduledExecutor(runnable -> {
        Thread thread = new Thread(runnable, "apex-ssh-timer");
        thread.setDaemon(true);
        return thread;
    });
    private final DeviceAuthHelper auth = new DeviceAuthHelper();
    private final Map<Integer, SSHClient> clients = new ConcurrentHashMap<>();
    private final Set<SSHClient> connecting = ConcurrentHashMap.newKeySet();
    private final Map<Integer, Session> sessions = new ConcurrentHashMap<>();
    private final Map<Integer, OutputStream> inputs = new ConcurrentHashMap<>();
    private final Set<Integer> closedStreams = ConcurrentHashMap.newKeySet();
    private final AtomicInteger next = new AtomicInteger(1);
    private volatile boolean destroyed;

    @Override
    public void load() {
        SshSecurity.install();
    }

    @Override
    protected void handleOnDestroy() {
        destroyed = true;
        auth.destroy();
        for (SSHClient client : connecting) closeQuietly(client);
        connecting.clear();
        for (Session session : sessions.values()) closeQuietly(session);
        sessions.clear();
        inputs.clear();
        for (SSHClient client : clients.values()) closeQuietly(client);
        clients.clear();
        timers.shutdownNow();
        work.shutdownNow();
        super.handleOnDestroy();
    }

    // ---- Connect -----------------------------------------------------------

    @PluginMethod
    public void connect(PluginCall call) {
        String host = call.getString("host");
        String user = call.getString("user");
        if (host == null || user == null) {
            call.reject("Missing host or user.");
            return;
        }
        Integer port = call.getInt("port", 22);
        if (!SshExecSupport.isValidPort(port)) {
            call.reject("Port must be between 1 and 65535.", "reach");
            return;
        }
        String known = call.getString("known");
        String password = call.getString("password");
        String key = call.getString("key");
        String passphrase = call.getString("passphrase");

        work.execute(() -> {
            if (destroyed) {
                call.reject("SSH was cancelled.");
                return;
            }
            // Validate/parse the private key BEFORE connecting so bad keys or
            // wrong passphrases fail locally and nothing is sent to the server.
            KeyProvider provider = null;
            if (key != null && !key.isEmpty()) {
                try {
                    provider = keyProvider(key, passphrase);
                } catch (Exception e) {
                    reject(call, e);
                    return;
                }
            }

            Seen check = new Seen(known);
            SSHClient client = new SSHClient();
            connecting.add(client);
            try {
                client.addHostKeyVerifier(check);
                client.setConnectTimeout(CONNECT_TIMEOUT_MS);
                client.setTimeout(SOCKET_TIMEOUT_MS);
                try {
                    client.connect(host, port);
                } catch (Exception e) {
                    if (check.changed) throw new SshError("key", check.seen);
                    if (check.unreadable) throw new SshError("key", "The server's key couldn't be read, so it wasn't trusted.");
                    if (check.seen.isEmpty()) throw new SshError("reach", "No answer on port " + port + ".");
                    throw new SshError("signin", "The server didn't accept this sign-in.", check.seen);
                }
                if (destroyed) {
                    throw new SshError("reach", "SSH was cancelled.");
                }
                try {
                    if (provider == null) {
                        client.authPassword(user, password == null ? "" : password);
                    } else {
                        client.authPublickey(user, provider);
                    }
                } catch (Exception e) {
                    throw new SshError("signin", "The server didn't accept this sign-in.", check.seen);
                }
                if (destroyed) {
                    throw new SshError("reach", "SSH was cancelled.");
                }
                int handle = next.getAndIncrement();
                clients.put(handle, client);
                connecting.remove(client);
                if (destroyed) {
                    clients.remove(handle);
                    closeQuietly(client);
                    throw new SshError("reach", "SSH was cancelled.");
                }
                JSObject out = new JSObject();
                out.put("handle", handle);
                out.put("fingerprint", check.seen);
                call.resolve(out);
            } catch (Exception e) {
                connecting.remove(client);
                closeQuietly(client);
                reject(call, e);
            }
        });
    }

    private static KeyProvider keyProvider(String text, String passphrase) throws Exception {
        OpenSSHKeyFile provider = new OpenSSHKeyFile();
        char[] pass = passphrase == null || passphrase.isEmpty() ? null : passphrase.toCharArray();
        // sshj's PasswordFinder has two methods, so it needs a small class, not a lambda.
        PasswordFinder finder = pass == null ? null : new PasswordFinder() {
            @Override
            public char[] reqPassword(Resource<?> resource) {
                return pass;
            }

            @Override
            public boolean shouldRetry(Resource<?> resource) {
                return false;
            }
        };
        try {
            // No separate public-key text: the private key file carries it.
            provider.init(new StringReader(text), null, finder);
        } catch (Exception e) {
            throw new SshError("signin", pass == null
                    ? "This key couldn't be read."
                    : "The key didn't unlock. Check the passphrase. Nothing was sent.");
        }
        KeyType type = provider.getType();
        if (type != KeyType.ED25519 && type != KeyType.RSA) {
            throw new SshError("signin", "This key type won't work here. Use an ed25519 or RSA key.");
        }
        return provider;
    }

    // ---- Commands ----------------------------------------------------------

    /** {handle, command, stdin?, timeoutS?} -> {code, stdout, stderr} */
    @PluginMethod
    public void exec(PluginCall call) {
        Integer handle = call.getInt("handle");
        String command = call.getString("command");
        if (handle == null || command == null) {
            call.reject("Missing command.");
            return;
        }
        String stdin = call.getString("stdin");
        int timeoutS = SshExecSupport.clampTimeoutSeconds(call.getInt("timeoutS", SshExecSupport.DEFAULT_TIMEOUT_S));
        work.execute(() -> {
            SSHClient client = clients.get(handle);
            if (client == null) {
                call.reject("Signed out.");
                return;
            }
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            ByteArrayOutputStream err = new ByteArrayOutputStream();
            AtomicBoolean timedOut = new AtomicBoolean(false);
            boolean failed = false;
            Integer exitStatus = null;
            Session session = null;
            Session.Command run = null;
            ScheduledFuture<?> timer = null;
            Future<?> outTask = null;
            Future<?> errTask = null;
            try {
                session = client.startSession();
                run = session.exec(command);
                Session.Command activeRun = run;
                Session activeSession = session;
                timer = timers.schedule(() -> {
                    timedOut.set(true);
                    closeQuietly(activeRun);
                    closeQuietly(activeSession);
                }, timeoutS, TimeUnit.SECONDS);

                if (stdin != null) {
                    try (OutputStream in = run.getOutputStream()) {
                        in.write(stdin.getBytes(StandardCharsets.UTF_8));
                        in.flush();
                    }
                }

                InputStream stdoutStream = run.getInputStream();
                InputStream stderrStream = run.getErrorStream();
                outTask = work.submit(() -> SshExecSupport.drainBounded(stdoutStream, out, SshExecSupport.MAX_EXEC_OUTPUT_BYTES));
                errTask = work.submit(() -> SshExecSupport.drainBounded(stderrStream, err, SshExecSupport.MAX_EXEC_OUTPUT_BYTES));

                awaitQuietly(outTask, timeoutS * 1000L + READER_JOIN_TIMEOUT_MS);
                awaitQuietly(errTask, READER_JOIN_TIMEOUT_MS);
                run.join(READER_JOIN_TIMEOUT_MS, TimeUnit.MILLISECONDS);
                exitStatus = run.getExitStatus();
            } catch (Exception e) {
                failed = true;
            } finally {
                if (timer != null) timer.cancel(false);
                if (run != null) closeQuietly(run);
                if (session != null) closeQuietly(session);
                if (outTask != null) awaitQuietly(outTask, READER_JOIN_TIMEOUT_MS);
                if (errTask != null) awaitQuietly(errTask, READER_JOIN_TIMEOUT_MS);
            }

            int code = SshExecSupport.resolveExitCode(timedOut.get(), failed, exitStatus);
            JSObject result = new JSObject();
            result.put("code", code);
            result.put("stdout", SshExecSupport.toUtf8(out));
            result.put("stderr", SshExecSupport.toUtf8(err));
            call.resolve(result);
        });
    }

    /** {handle, command} -> {stream}; lines arrive as "ssh" events. */
    @PluginMethod
    public void open(PluginCall call) {
        Integer handle = call.getInt("handle");
        String command = call.getString("command");
        if (handle == null || command == null) {
            call.reject("Missing command.");
            return;
        }
        SSHClient client = clients.get(handle);
        if (client == null) {
            call.reject("Signed out.");
            return;
        }
        int stream = next.getAndIncrement();
        work.execute(() -> {
            AtomicBoolean resolved = new AtomicBoolean(false);
            AtomicBoolean ended = new AtomicBoolean(false);
            boolean failed = false;
            Integer exitStatus = null;
            Session session = null;
            Session.Command run = null;
            Future<?> errTask = null;
            try {
                if (destroyed || closedStreams.contains(stream)) {
                    throw new IllegalStateException("That command was stopped.");
                }
                session = client.startSession();
                run = session.exec(command);
                if (destroyed || closedStreams.contains(stream)) {
                    throw new IllegalStateException("That command was stopped.");
                }
                sessions.put(stream, session);
                inputs.put(stream, run.getOutputStream());
                if (destroyed || closedStreams.contains(stream)) {
                    sessions.remove(stream);
                    inputs.remove(stream);
                    throw new IllegalStateException("That command was stopped.");
                }
                // Resolve before any output: the app subscribes to the stream first.
                JSObject out = new JSObject();
                out.put("stream", stream);
                resolved.set(true);
                call.resolve(out);

                InputStream stderrStream = run.getErrorStream();
                errTask = work.submit(() -> SshExecSupport.drainDiscard(stderrStream));
                SshExecSupport.readLinesUtf8(run.getInputStream(), SshExecSupport.MAX_STREAM_LINE_BYTES, line -> {
                    JSObject note = new JSObject();
                    note.put("stream", stream);
                    note.put("line", line);
                    notify("ssh", note);
                });
                run.join(READER_JOIN_TIMEOUT_MS, TimeUnit.MILLISECONDS);
                exitStatus = run.getExitStatus();
            } catch (Exception e) {
                failed = true;
                if (!resolved.get()) {
                    sessions.remove(stream);
                    inputs.remove(stream);
                    closedStreams.remove(stream);
                    if (run != null) closeQuietly(run);
                    if (session != null) closeQuietly(session);
                    reject(call, e);
                    return;
                }
            } finally {
                sessions.remove(stream);
                inputs.remove(stream);
                closedStreams.remove(stream);
                if (run != null) closeQuietly(run);
                if (session != null) closeQuietly(session);
                if (errTask != null) awaitQuietly(errTask, READER_JOIN_TIMEOUT_MS);
            }

            if (resolved.get() && ended.compareAndSet(false, true)) {
                int code = SshExecSupport.resolveExitCode(false, failed, exitStatus);
                JSObject end = new JSObject();
                end.put("stream", stream);
                end.put("end", code);
                notify("ssh", end);
            }
        });
    }

    /** {stream, text} -> {} */
    @PluginMethod
    public void write(PluginCall call) {
        Integer stream = call.getInt("stream");
        String text = call.getString("text");
        if (stream == null || text == null) {
            call.reject("Missing text.");
            return;
        }
        OutputStream in = inputs.get(stream);
        if (in == null) {
            call.reject("That command has ended.");
            return;
        }
        work.execute(() -> {
            try {
                in.write(text.getBytes(StandardCharsets.UTF_8));
                in.flush();
                call.resolve();
            } catch (Exception e) {
                reject(call, e);
            }
        });
    }

    /** {stream} -> {} */
    @PluginMethod
    public void closeStream(PluginCall call) {
        Integer stream = call.getInt("stream");
        if (stream != null) {
            closedStreams.add(stream);
            Session session = sessions.remove(stream);
            inputs.remove(stream);
            if (session != null) closeQuietly(session);
        }
        call.resolve();
    }

    /** {handle} -> {} */
    @PluginMethod
    public void disconnect(PluginCall call) {
        Integer handle = call.getInt("handle");
        SSHClient client = handle == null ? null : clients.remove(handle);
        if (client != null) closeQuietly(client);
        call.resolve();
    }

    // ---- Saved sign-ins ----------------------------------------------------

    /** {id, text} -> {} */
    @PluginMethod
    public void saveSignIn(PluginCall call) {
        String id = call.getString("id");
        String text = call.getString("text");
        if (id == null || text == null) {
            call.reject("Missing sign-in.");
            return;
        }
        FragmentActivity activity = getActivity();
        String unavailable = DeviceAuthHelper.availabilityError(activity);
        if (unavailable != null) {
            call.reject(unavailable, "signin");
            return;
        }
        Cipher cipher;
        try {
            cipher = Sealed.prepareEncryptCipher();
        } catch (Exception e) {
            call.reject("This phone's Keystore couldn't protect the sign-in. Enter it manually instead.", "signin");
            return;
        }
        auth.authenticateCrypto(
                activity,
                "Save SSH sign-in",
                "Confirm your identity to protect this sign-in on this phone",
                cipher,
                new DeviceAuthHelper.CryptoCallback() {
                    @Override
                    public void onSucceeded(Cipher authenticatedCipher) {
                        work.execute(() -> {
                            try {
                                String sealed = Sealed.finishEncrypt(authenticatedCipher, text);
                                boolean saved = prefs().edit().putString(id, sealed).commit();
                                if (!saved) {
                                    call.reject("The sign-in couldn't be saved to this phone.", "signin");
                                    return;
                                }
                                call.resolve();
                            } catch (Exception e) {
                                call.reject("This phone's Keystore wouldn't seal the sign-in.", "signin");
                            }
                        });
                    }

                    @Override
                    public void onError(String message, boolean cancelled) {
                        call.reject(message, "signin");
                    }
                }
        );
    }

    /** {id} -> {text} */
    @PluginMethod
    public void readSignIn(PluginCall call) {
        String id = call.getString("id");
        if (id == null) {
            call.reject("Missing machine.");
            return;
        }
        String sealed = prefs().getString(id, null);
        if (sealed == null) {
            call.reject("Nothing saved for this machine.", "signin");
            return;
        }
        // Reject legacy unprotected blobs immediately without showing a prompt.
        if (!Sealed.isProtectedBlob(sealed)) {
            call.reject("This saved sign-in predates device-lock protection. Forget it and save it again, or enter it manually.", "signin");
            return;
        }
        FragmentActivity activity = getActivity();
        String unavailable = DeviceAuthHelper.availabilityError(activity);
        if (unavailable != null) {
            call.reject(unavailable, "signin");
            return;
        }
        Cipher cipher;
        try {
            cipher = Sealed.prepareDecryptCipher(sealed);
        } catch (KeyPermanentlyInvalidatedException e) {
            call.reject("Your device lock or biometrics changed, so this saved sign-in can't be opened. Forget it and save it again, or enter it manually.", "signin");
            return;
        } catch (Exception e) {
            call.reject("This sign-in can't be read on this phone. Forget it and save it again.", "signin");
            return;
        }
        auth.authenticateCrypto(
                activity,
                "Use saved SSH sign-in",
                "Confirm your identity to unlock the saved sign-in",
                cipher,
                new DeviceAuthHelper.CryptoCallback() {
                    @Override
                    public void onSucceeded(Cipher authenticatedCipher) {
                        work.execute(() -> {
                            try {
                                String text = Sealed.finishDecrypt(authenticatedCipher, sealed);
                                JSObject out = new JSObject();
                                out.put("text", text);
                                call.resolve(out);
                            } catch (Exception e) {
                                call.reject("This sign-in can't be read on this phone. Forget it and save it again.", "signin");
                            }
                        });
                    }

                    @Override
                    public void onError(String message, boolean cancelled) {
                        call.reject(message, "signin");
                    }
                }
        );
    }

    /** {id} -> {} */
    @PluginMethod
    public void forgetSignIn(PluginCall call) {
        String id = call.getString("id");
        if (id != null) prefs().edit().remove(id).apply();
        call.resolve();
    }

    // ---- Helpers -----------------------------------------------------------

    private SharedPreferences prefs() {
        return getContext().getSharedPreferences(PREFS, 0);
    }

    private void notify(String name, JSObject data) {
        if (destroyed || getBridge() == null) return;
        getBridge().executeOnMainThread(() -> notifyListeners(name, data));
    }

    private static void awaitQuietly(Future<?> future, long timeoutMs) {
        try {
            future.get(timeoutMs, TimeUnit.MILLISECONDS);
        } catch (Exception ignored) {
            future.cancel(true);
        }
    }

    private static void closeQuietly(AutoCloseable closeable) {
        try {
            closeable.close();
        } catch (Exception ignored) {
            // Already gone.
        }
    }

    private static void reject(PluginCall call, Exception e) {
        if (e instanceof SshError) {
            SshError error = (SshError) e;
            JSObject data = new JSObject();
            data.put("seen", error.seen);
            call.reject(error.getMessage(), error.stage, null, data);
        } else {
            call.reject(e.getMessage() == null ? "SSH didn't connect." : e.getMessage());
        }
    }

    private static class SshError extends Exception {
        final String stage;
        final String seen;

        SshError(String stage, String message) {
            this(stage, message, "");
        }

        SshError(String stage, String message, String seen) {
            super(message);
            this.stage = stage;
            this.seen = seen == null ? "" : seen;
        }
    }

    /**
     * Checks the server's key against the one saved for it and refuses a
     * changed key, so sign-in never happens against an untrusted server.
     */
    private static class Seen implements HostKeyVerifier {
        private final String known;
        String seen = "";
        boolean changed;
        boolean unreadable;

        Seen(String known) {
            this.known = known;
        }

        @Override
        public boolean verify(String hostname, int port, PublicKey key) {
            String fingerprint = fingerprint(key);
            seen = fingerprint;
            // A key we can't turn into a fingerprint can't be compared or
            // saved, so it is refused rather than trusted unseen.
            unreadable = fingerprint.isEmpty();
            changed = known != null && !known.isEmpty() && !known.equals(fingerprint);
            // False stops the connection here; connect() reports it as "key".
            return !changed && !unreadable;
        }

        @Override
        public List<String> findExistingAlgorithms(String hostname, int port) {
            return Collections.emptyList();
        }

        /**
         * OpenSSH's format: SHA-256 over the key's wire blob, base64, no
         * padding. The same string the iPhone shows, so a saved key matches
         * on either phone.
         */
        private static String fingerprint(PublicKey key) {
            try {
                Buffer.PlainBuffer blob = new Buffer.PlainBuffer();
                KeyType.fromKey(key).putPubKeyIntoBuffer(key, blob);
                byte[] digest = MessageDigest.getInstance("SHA-256").digest(blob.getCompactData());
                return "SHA256:" + Base64.getEncoder().withoutPadding().encodeToString(digest);
            } catch (Exception e) {
                return "";
            }
        }
    }
}
