package dev.apexdeck.phone;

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
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * SSH sessions and saved sign-ins.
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

    private final ExecutorService work = Executors.newCachedThreadPool();
    private final Map<Integer, SSHClient> clients = new ConcurrentHashMap<>();
    private final Map<Integer, Session> sessions = new ConcurrentHashMap<>();
    private final Map<Integer, OutputStream> inputs = new ConcurrentHashMap<>();
    private final AtomicInteger next = new AtomicInteger(1);

    @Override
    protected void handleOnDestroy() {
        for (SSHClient client : clients.values()) closeQuietly(client);
        clients.clear();
        sessions.clear();
        inputs.clear();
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
        String known = call.getString("known");
        String password = call.getString("password");
        String key = call.getString("key");
        String passphrase = call.getString("passphrase");
        work.execute(() -> {
            Seen check = new Seen(known);
            SSHClient client = new SSHClient();
            try {
                client.addHostKeyVerifier(check);
                client.setConnectTimeout(CONNECT_TIMEOUT_MS);
                try {
                    client.connect(host, port);
                } catch (Exception e) {
                    if (check.changed) throw new SshError("key", check.seen);
                    if (check.unreadable) throw new SshError("key", "The server's key couldn't be read, so it wasn't trusted.");
                    if (check.seen.isEmpty()) throw new SshError("reach", "No answer on port " + port + ".");
                    throw new SshError("signin", "The server didn't accept this sign-in.", check.seen);
                }
                try {
                    if (key == null || key.isEmpty()) {
                        client.authPassword(user, password == null ? "" : password);
                    } else {
                        client.authPublickey(user, keyProvider(key, passphrase));
                    }
                } catch (Exception e) {
                    throw new SshError("signin", "The server didn't accept this sign-in.", check.seen);
                }
                int handle = next.getAndIncrement();
                clients.put(handle, client);
                JSObject out = new JSObject();
                out.put("handle", handle);
                out.put("fingerprint", check.seen);
                call.resolve(out);
            } catch (Exception e) {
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
        // No separate public-key text: the private key file carries it.
        provider.init(new StringReader(text), null, finder);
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
        Integer timeout = call.getInt("timeoutS", 60);
        work.execute(() -> {
            SSHClient client = clients.get(handle);
            if (client == null) {
                call.reject("Signed out.");
                return;
            }
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            ByteArrayOutputStream err = new ByteArrayOutputStream();
            int code = 0;
            try (Session session = client.startSession()) {
                Session.Command run = session.exec(command);
                if (stdin != null) {
                    try (OutputStream in = run.getOutputStream()) {
                        in.write(stdin.getBytes(StandardCharsets.UTF_8));
                        in.flush();
                    }
                }
                Thread clock = timeoutOut(run, timeout);
                copy(run.getInputStream(), out);
                copy(run.getErrorStream(), err);
                run.join();
                clock.interrupt();
                Integer status = run.getExitStatus();
                if (status != null) code = status;
            } catch (Exception e) {
                code = -1;
            }
            JSObject result = new JSObject();
            result.put("code", code);
            result.put("stdout", out.toString(StandardCharsets.UTF_8));
            result.put("stderr", err.toString(StandardCharsets.UTF_8));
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
            int code = 0;
            try {
                Session session = client.startSession();
                Session.Command run = session.exec(command);
                sessions.put(stream, session);
                inputs.put(stream, run.getOutputStream());
                // Resolve before any output: the app subscribes to the stream first.
                JSObject out = new JSObject();
                out.put("stream", stream);
                call.resolve(out);
                readLines(run.getInputStream(), stream);
                run.join();
                Integer status = run.getExitStatus();
                if (status != null) code = status;
                session.close();
            } catch (Exception e) {
                code = -1;
            }
            sessions.remove(stream);
            inputs.remove(stream);
            JSObject end = new JSObject();
            end.put("stream", stream);
            end.put("end", code);
            notify("ssh", end);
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
        String sealed;
        try {
            sealed = Sealed.seal(text);
        } catch (Exception e) {
            call.reject("This phone's Keystore wouldn't seal the sign-in.");
            return;
        }
        prefs().edit().putString(id, sealed).apply();
        call.resolve();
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
            call.reject("Nothing saved for this machine.");
            return;
        }
        String text;
        try {
            text = Sealed.open(sealed);
        } catch (Exception e) {
            call.reject("This sign-in can't be read on this phone. Save it again.");
            return;
        }
        JSObject out = new JSObject();
        out.put("text", text);
        call.resolve(out);
    }

    /** {id} -> {} */
    @PluginMethod
    public void forgetSignIn(PluginCall call) {
        String id = call.getString("id");
        if (id != null) prefs().edit().remove(id).apply();
        call.resolve();
    }

    // ---- Helpers -----------------------------------------------------------

    private android.content.SharedPreferences prefs() {
        return getContext().getSharedPreferences(PREFS, 0);
    }

    private void notify(String name, JSObject data) {
        getBridge().executeOnMainThread(() -> notifyListeners(name, data));
    }

    private static void copy(InputStream from, ByteArrayOutputStream to) {
        byte[] buffer = new byte[8192];
        try {
            int read;
            while ((read = from.read(buffer)) > 0) to.write(buffer, 0, read);
        } catch (Exception ignored) {
            // The channel closed; whatever arrived is the output.
        }
    }

    /** Splits the output on newlines and reports each line as an event. */
    private void readLines(InputStream from, int stream) {
        StringBuilder held = new StringBuilder();
        byte[] buffer = new byte[8192];
        try {
            int read;
            while ((read = from.read(buffer)) > 0) {
                held.append(new String(buffer, 0, read, StandardCharsets.UTF_8));
                int end;
                while ((end = held.indexOf("\n")) >= 0) {
                    JSObject note = new JSObject();
                    note.put("stream", stream);
                    note.put("line", held.substring(0, end));
                    notify("ssh", note);
                    held.delete(0, end + 1);
                }
            }
        } catch (Exception ignored) {
            // Ended or cancelled; the "end" event follows.
        }
    }

    private static Thread timeoutOut(Session.Command run, int seconds) {
        Thread clock = new Thread(() -> {
            try {
                Thread.sleep(seconds * 1000L);
                // Closing the channel ends a command that ran too long.
                run.close();
            } catch (InterruptedException ignored) {
                // Finished in time.
            } catch (Exception ignored) {
                // The channel was already gone.
            }
        }, "apex-ssh-timeout");
        clock.setDaemon(true);
        clock.start();
        return clock;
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
        public java.util.List<String> findExistingAlgorithms(String hostname, int port) {
            return java.util.Collections.emptyList();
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
