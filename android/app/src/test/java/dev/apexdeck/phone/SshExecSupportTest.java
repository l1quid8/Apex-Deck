package dev.apexdeck.phone;

import org.junit.Test;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.PipedInputStream;
import java.io.PipedOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class SshExecSupportTest {

    @Test
    public void resolveExitCodeNeverTreatsTimeoutFailureOrMissingStatusAsSuccess() {
        assertEquals(-1, SshExecSupport.resolveExitCode(true, false, 0));
        assertEquals(-1, SshExecSupport.resolveExitCode(false, true, 0));
        assertEquals(-1, SshExecSupport.resolveExitCode(false, false, null));
        assertEquals(0, SshExecSupport.resolveExitCode(false, false, 0));
        assertEquals(1, SshExecSupport.resolveExitCode(false, false, 1));
        assertEquals(127, SshExecSupport.resolveExitCode(false, false, 127));
    }

    @Test
    public void clampTimeoutAndValidatePort() {
        assertEquals(SshExecSupport.DEFAULT_TIMEOUT_S, SshExecSupport.clampTimeoutSeconds(null));
        assertEquals(SshExecSupport.DEFAULT_TIMEOUT_S, SshExecSupport.clampTimeoutSeconds(0));
        assertEquals(SshExecSupport.DEFAULT_TIMEOUT_S, SshExecSupport.clampTimeoutSeconds(-5));
        assertEquals(15, SshExecSupport.clampTimeoutSeconds(15));
        assertEquals(SshExecSupport.MAX_TIMEOUT_S, SshExecSupport.clampTimeoutSeconds(99999));

        assertFalse(SshExecSupport.isValidPort(null));
        assertFalse(SshExecSupport.isValidPort(0));
        assertFalse(SshExecSupport.isValidPort(-1));
        assertFalse(SshExecSupport.isValidPort(65536));
        assertTrue(SshExecSupport.isValidPort(22));
        assertTrue(SshExecSupport.isValidPort(65535));
    }

    @Test
    public void drainBoundedTruncatesOutputWhileStillDrainingStream() throws Exception {
        byte[] payload = new byte[5000];
        for (int i = 0; i < payload.length; i++) payload[i] = 'a';
        final int[] totalRead = {0};
        InputStream counting = new ByteArrayInputStream(payload) {
            @Override
            public int read(byte[] b, int off, int len) {
                int n = super.read(b, off, len);
                if (n > 0) totalRead[0] += n;
                return n;
            }
        };
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        SshExecSupport.drainBounded(counting, out, 1024);

        assertEquals(payload.length, totalRead[0]);
        String text = SshExecSupport.toUtf8(out);
        assertTrue(text.endsWith("\n[output truncated]"));
        assertTrue(text.startsWith("aaaa"));
    }

    @Test
    public void concurrentStdoutAndLargeStderrDrainWithoutDeadlock() throws Exception {
        PipedOutputStream outPipe = new PipedOutputStream();
        PipedInputStream outIn = new PipedInputStream(outPipe, 4096);
        PipedOutputStream errPipe = new PipedOutputStream();
        PipedInputStream errIn = new PipedInputStream(errPipe, 4096);

        ExecutorService pool = Executors.newFixedThreadPool(3);
        try {
            Future<?> writer = pool.submit(() -> {
                try {
                    byte[] chunk = new byte[8192];
                    for (int i = 0; i < chunk.length; i++) chunk[i] = 'e';
                    for (int i = 0; i < 16; i++) {
                        errPipe.write(chunk);
                    }
                    errPipe.close();
                    outPipe.write("done\n".getBytes(StandardCharsets.UTF_8));
                    outPipe.close();
                } catch (IOException e) {
                    throw new RuntimeException(e);
                }
            });
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            ByteArrayOutputStream err = new ByteArrayOutputStream();
            Future<?> readOut = pool.submit(() -> SshExecSupport.drainBounded(outIn, out, 65536));
            Future<?> readErr = pool.submit(() -> SshExecSupport.drainBounded(errIn, err, 65536));

            writer.get(5, TimeUnit.SECONDS);
            readOut.get(5, TimeUnit.SECONDS);
            readErr.get(5, TimeUnit.SECONDS);

            assertEquals("done\n", SshExecSupport.toUtf8(out));
            assertTrue(SshExecSupport.toUtf8(err).endsWith("\n[output truncated]"));
        } finally {
            pool.shutdownNow();
        }
    }

    @Test
    public void readLinesUtf8PreservesMultibyteCharsSplitAcrossChunks() throws Exception {
        byte[] emoji = "\uD83D\uDE80".getBytes(StandardCharsets.UTF_8); // 4-byte UTF-8
        ByteArrayOutputStream raw = new ByteArrayOutputStream();
        for (int i = 0; i < SshExecSupport.IO_BUFFER_BYTES - 1; i++) {
            raw.write('x');
        }
        raw.write(emoji, 0, emoji.length);
        raw.write('\n');
        raw.write("ok\n".getBytes(StandardCharsets.UTF_8));

        List<String> lines = new ArrayList<>();
        SshExecSupport.readLinesUtf8(new ByteArrayInputStream(raw.toByteArray()), SshExecSupport.MAX_STREAM_LINE_BYTES, lines::add);

        assertEquals(2, lines.size());
        assertTrue(lines.get(0).endsWith("\uD83D\uDE80"));
        assertEquals("ok", lines.get(1));
    }

    @Test
    public void readLinesUtf8CapsSingleLineSize() {
        byte[] big = new byte[200];
        for (int i = 0; i < big.length; i++) big[i] = 'z';
        big[big.length - 1] = '\n';

        List<String> lines = new ArrayList<>();
        SshExecSupport.readLinesUtf8(new ByteArrayInputStream(big), 32, lines::add);

        assertEquals(1, lines.size());
        assertEquals(32, lines.get(0).length());
    }
}
