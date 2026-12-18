package cc.groova.android.poc;

import android.app.Activity;
import android.content.ContentResolver;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.UUID;
import java.util.concurrent.atomic.AtomicReference;

/** Import just the document the user selected; no media library permission. */
final class AudioImport {
    static final int REQUEST = 1764;
    private final AtomicReference<String> result = new AtomicReference<>();

    private boolean pickingPlaylist;

    void pick(Activity activity, boolean playlist) {
        result.set(null);
        pickingPlaylist = playlist;
        String[] types = playlist ? new String[]{"text/csv", "text/comma-separated-values", "application/json", "text/plain"}
                : new String[]{"audio/mp4", "audio/x-m4a", "audio/m4a"};
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                .setType(playlist ? "*/*" : "audio/*").putExtra(Intent.EXTRA_MIME_TYPES, types);
        try {
            activity.startActivityForResult(intent, REQUEST);
        } catch (RuntimeException unavailable) {
            result.set("error");
        }
    }

    String take() { return result.getAndSet(null); }

    void receive(Activity activity, int status, Intent data) {
        Uri uri = data == null ? null : data.getData();
        if (status != Activity.RESULT_OK || uri == null) { result.set(""); return; }
        if (!"content".equals(uri.getScheme())) { result.set("error"); return; }
        boolean playlist = pickingPlaylist;
        File dir = new File(activity.getFilesDir(), "offline");
        ContentResolver resolver = activity.getApplicationContext().getContentResolver();
        new Thread(() -> {
            String key = UUID.randomUUID().toString().replace("-", "");
            File file = new File(dir, key + (playlist ? ".list" : ".m4a"));
            try {
                String title = playlist ? "Groova" : "M4A";
                try (Cursor cursor = resolver.query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
                    if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) {
                        title = cursor.getString(0).replaceFirst(playlist ? "(?i)\\.(csv|json)$" : "(?i)\\.m4a$", "");
                    }
                }
                if (!dir.isDirectory() && !dir.mkdirs()) throw new IOException();
                try (InputStream input = resolver.openInputStream(uri); FileOutputStream output = new FileOutputStream(file)) {
                    if (input == null) throw new IOException();
                    byte[] buffer = new byte[65536];
                    long total = 0;
                    for (int count; (count = input.read(buffer)) != -1;) {
                        total += count;
                        if (total > (playlist ? 6L : 256L) * 1024 * 1024) throw new IOException();
                        output.write(buffer, 0, count);
                    }
                }
                result.set(key + ":" + title);
            } catch (IOException | RuntimeException error) {
                file.delete();
                result.set("error");
            }
        }, "Groova file import").start();
    }
}
