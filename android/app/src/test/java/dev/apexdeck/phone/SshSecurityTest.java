package dev.apexdeck.phone;

import net.schmizz.sshj.common.SecurityUtils;

import org.bouncycastle.jce.provider.BouncyCastleProvider;
import org.junit.After;
import org.junit.Before;
import org.junit.Test;

import java.security.Provider;
import java.security.Security;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;

public class SshSecurityTest {

    /** Stands in for Android's own "BC", which has none of the curves sshj needs. */
    private static class CutDownBc extends Provider {
        CutDownBc() {
            super("BC", 1.0, "cut-down");
        }
    }

    @Before
    @After
    public void clear() {
        Security.removeProvider("BC");
    }

    @Test
    public void replacesTheCutDownProviderInPlace() throws Exception {
        Security.insertProviderAt(new CutDownBc(), 2);
        String first = Security.getProviders()[0].getName();
        int count = Security.getProviders().length;

        SshSecurity.install();

        assertEquals(first, Security.getProviders()[0].getName());
        assertTrue(Security.getProviders()[1] instanceof BouncyCastleProvider);
        assertEquals(count, Security.getProviders().length);
        // The lookups sshj makes by name for its key exchange and host keys.
        assertEquals("BC", SecurityUtils.getSecurityProvider());
        assertNotNull(SecurityUtils.getKeyPairGenerator("X25519"));
        assertNotNull(SecurityUtils.getKeyAgreement("X25519"));
        assertNotNull(SecurityUtils.getKeyFactory("Ed25519"));
        assertNotNull(SecurityUtils.getSignature("Ed25519"));
    }

    @Test
    public void addsItWhenMissingAndLeavesItWhenPresent() {
        SshSecurity.install();
        Provider installed = Security.getProvider("BC");
        assertTrue(installed instanceof BouncyCastleProvider);

        SshSecurity.install();
        assertSame(installed, Security.getProvider("BC"));
    }
}
