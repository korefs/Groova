package cc.groova.android.poc;

import android.media.MediaDataSource;

import java.io.IOException;
import java.util.concurrent.CancellationException;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

/** Seekable AAC input. Keep the signed URL out of the system player's HTTP stack. */
final class GroovaSource extends MediaDataSource {
    private static final int BLOCK = 256 * 1024;
    private static final ExecutorService downloads = Executors.newFixedThreadPool(2);
    private static native byte[] readRange(String url, long start, int size);

    private final String url;
    private final long length;
    private long blockStart = -1;
    private byte[] block;
    private long pendingStart;
    private Future<byte[]> pending;
    private boolean closed;

    GroovaSource(String url, long length) {
        this.url = url;
        this.length = length;
    }

    @Override public long getSize() { return length; }

    // Don't hold the close lock while waiting for the network. A skip must
    // unblock MediaPlayer.release() immediately, even if a request is stalled.
    private synchronized Future<byte[]> fetch(long start) throws IOException {
        if (closed) throw new IOException();
        if (pending == null || start != pendingStart) {
            if (pending != null) pending.cancel(true);
            pendingStart = start;
            int count = (int) Math.min(BLOCK, length - start);
            pending = downloads.submit(() -> readRange(url, start, count));
        }
        return pending;
    }

    private final Object reader = new Object();

    @Override public int readAt(long position, byte[] buffer, int offset, int size) throws IOException {
        if (size == 0) return 0;
        if (position < 0) throw new IOException();
        if (position >= length) return -1;
        synchronized (reader) {
            long start = position - position % BLOCK;
            if (start != blockStart) {
                try {
                    byte[] data = fetch(start).get();
                    if (data == null || data.length != Math.min(BLOCK, length - start)) throw new IOException();
                    block = data;
                    blockStart = start;
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    throw new IOException();
                } catch (ExecutionException | CancellationException e) {
                    throw new IOException();
                }
            }
            int within = (int) (position - start);
            int count = Math.min(size, block.length - within);
            System.arraycopy(block, within, buffer, offset, count);
            // One block of lookahead prevents a network stall at each boundary.
            if (within + count >= BLOCK / 2 && start + block.length < length) fetch(start + block.length);
            return count;
        }
    }

    @Override public synchronized void close() {
        closed = true;
        if (pending != null) pending.cancel(true);
        pending = null;
    }
}
