package dev.apexdeck.phone;

import org.bouncycastle.jce.provider.BouncyCastleProvider;

import java.security.Provider;
import java.security.Security;

/**
 * Gives sshj the full BouncyCastle provider.
 *
 * sshj asks for its algorithms from the provider named "BC". Android already
 * registers a cut-down one under that name, without X25519 or Ed25519, so
 * sshj keeps it and most servers fail at the key exchange. This swaps in the
 * full one that ships with the app.
 */
final class SshSecurity {

    private SshSecurity() {}

    /** Call before any sshj client is made or key is read. Safe to repeat. */
    static synchronized void install() {
        Provider current = Security.getProvider(BouncyCastleProvider.PROVIDER_NAME);
        if (current instanceof BouncyCastleProvider) return;
        BouncyCastleProvider full = new BouncyCastleProvider();
        if (current == null) {
            Security.addProvider(full);
            return;
        }
        // Keep its place in the order: the system's TLS and Keystore providers
        // come first and must stay ahead of it.
        int position = position(current);
        Security.removeProvider(BouncyCastleProvider.PROVIDER_NAME);
        Security.insertProviderAt(full, position);
    }

    private static int position(Provider wanted) {
        Provider[] all = Security.getProviders();
        for (int i = 0; i < all.length; i++) {
            if (all[i].getName().equals(wanted.getName())) return i + 1;
        }
        return all.length + 1;
    }
}
