package dev.apexdeck.phone;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;

/**
 * API 26-safe helpers for bounded SSH stream draining, UTF-8 decoding, and
 * exit-status resolution. Kept free of Android framework calls so JUnit unit
 * tests can exercise deadlock, truncation, timeout, and decoding edge cases.
 */
final class SshExecSupport {

    static final int DEFAULT_TIMEOUT_S = 60;
    static final int MAX_TIMEOUT_S = 900;
    static final int MAX_EXEC_OUTPUT_BYTES = 2 * 1024 * 1024;
    static final int MAX_STREAM_LINE_BYTES = 1024 * 1024;
    static final int IO_BUFFER_BYTES = 8192;

    interface LineSink {
        void onLine(String line);
    }

    private SshExecSupport() {}

    static int clampTimeoutSeconds(Integer requested) {
        if (requested == null || requested <= 0) return DEFAULT_TIMEOUT_S;
        return Math.min(requested, MAX_TIMEOUT_S);
    }

    static boolean isValidPort(Integer port) {
        return port != null && port >= 1 && port <= 65535;
    }

    /**
     * Resolves an exec/stream exit code. Timeout, failure, or missing exit
     * status must never be reported as success (0); real nonzero exit codes
     * are preserved verbatim.
     */
    static int resolveExitCode(boolean timedOut, boolean failed, Integer exitStatus) {
        if (timedOut || failed || exitStatus == null) return -1;
        return exitStatus;
    }

    /** API 26-safe UTF-8 decoding (avoids ByteArrayOutputStream.toString(Charset) from Java 10+). */
    static String toUtf8(ByteArrayOutputStream out) {
        return new String(out.toByteArray(), StandardCharsets.UTF_8);
    }

    /**
     * Reads an InputStream until EOF or error, capturing at most maxBytes into
     * out while continuing to drain any remaining bytes so the remote peer
     * cannot stall on a full SSH channel window.
     */
    static void drainBounded(InputStream from, ByteArrayOutputStream out, int maxBytes) {
        byte[] buffer = new byte[IO_BUFFER_BYTES];
        boolean truncated = false;
        try {
            int read;
            while ((read = from.read(buffer)) > 0) {
                int remaining = maxBytes - out.size();
                if (remaining > 0) {
                    int take = Math.min(read, remaining);
                    out.write(buffer, 0, take);
                    if (take < read) truncated = true;
                } else {
                    truncated = true;
                }
            }
        } catch (IOException ignored) {
            // Channel closed or cancelled; return whatever arrived.
        }
        if (truncated) {
            byte[] marker = "\n[output truncated]".getBytes(StandardCharsets.UTF_8);
            out.write(marker, 0, marker.length);
        }
    }

    /** Drains and discards an InputStream until EOF or close. */
    static void drainDiscard(InputStream from) {
        byte[] buffer = new byte[IO_BUFFER_BYTES];
        try {
            while (from.read(buffer) > 0) {
                // Discard to prevent SSH channel window stalls.
            }
        } catch (IOException ignored) {
            // Channel closed or cancelled.
        }
    }

    /**
     * Splits raw bytes on LF (0x0A) before decoding UTF-8 so multi-byte
     * characters split across read chunks are never corrupted. Caps buffered
     * bytes per line at maxLineBytes.
     */
    static void readLinesUtf8(InputStream from, int maxLineBytes, LineSink sink) {
        ByteArrayOutputStream held = new ByteArrayOutputStream();
        byte[] buffer = new byte[IO_BUFFER_BYTES];
        try {
            int read;
            while ((read = from.read(buffer)) > 0) {
                int start = 0;
                for (int i = 0; i < read; i++) {
                    if (buffer[i] == '\n') {
                        appendCapped(held, buffer, start, i - start, maxLineBytes);
                        sink.onLine(toUtf8(held));
                        held.reset();
                        start = i + 1;
                    }
                }
                if (start < read) {
                    appendCapped(held, buffer, start, read - start, maxLineBytes);
                }
            }
        } catch (IOException ignored) {
            // Ended or cancelled; caller emits the single "end" event.
        }
    }

    private static void appendCapped(ByteArrayOutputStream held, byte[] src, int offset, int length, int maxBytes) {
        int remaining = maxBytes - held.size();
        if (remaining <= 0 || length <= 0) return;
        held.write(src, offset, Math.min(length, remaining));
    }
}
