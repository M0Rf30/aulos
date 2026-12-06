// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

package io.github.m0rf30.aulos;

import android.app.Activity;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.content.UriPermission;
import android.database.Cursor;
import android.net.Uri;
import android.os.Environment;
import android.provider.DocumentsContract;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * The Storage Access Framework half of the app's file dialogs and of its writes to places the
 * app cannot open by path. Rust ({@code crates/aulos/src/android/storage.rs}) drives it over JNI.
 *
 * <p><b>Pickers.</b> {@link #start} launches ACTION_OPEN_DOCUMENT (files), ACTION_OPEN_DOCUMENT_TREE
 * (a folder) or ACTION_CREATE_DOCUMENT (a file to write) and returns at once; the answer comes
 * back through {@link #nativeResult} from a worker thread, so neither the UI thread nor the
 * app's own event thread ever waits on the user. The payload is {@code null} (cancelled),
 * {@code "O"} plus the values joined by U+001F, or {@code "E"} plus a message.
 * <ul>
 * <li>Files and folders come back as filesystem paths. A document id of the external storage
 * provider maps to a path ({@code primary:Music/a.flac} is {@code /storage/emulated/0/Music/a.flac},
 * {@code 1234-ABCD:x} is {@code /storage/1234-ABCD/x}), as does the Downloads provider's
 * {@code raw:} id. A file that has no path, or whose path this app cannot open, is copied to the
 * cache directory and that copy's path is returned. A folder without a path is an error.</li>
 * <li>A file to write comes back as a staging path in the cache directory: the caller writes
 * there and calls {@link #commitSave}, which copies the result into the document.</li>
 * </ul>
 *
 * <p><b>Writes into a folder.</b> The app writes by path wherever it can. When it cannot (the
 * folder is outside the media directories scoped storage lets it create files in),
 * {@link #redirectDir} hands out a staging directory instead, and {@link #commitFile} moves each
 * finished file from it into the folder through the persisted tree grant and the
 * ContentResolver.
 *
 * <p>Compiled by crates/aulos/android/package.sh (javac + d8) into the APK's classes2.dex.
 */
public final class Storage {
    public static final int FILES = 0;
    public static final int FOLDER = 1;
    public static final int SAVE = 2;

    private static final int REQUEST = 0x4175;
    private static final String SEPARATOR = "\u001f";
    private static final String EXTERNAL_STORAGE = "com.android.externalstorage.documents";
    private static final String DOWNLOADS = "com.android.providers.downloads.documents";
    private static final long KEEP_MS = 24L * 3600L * 1000L;

    /** Implemented in Rust, registered with RegisterNatives. */
    private static native void nativeResult(int id, String payload);

    /** A folder the app writes to through a tree grant instead of by path. */
    private static final class Target {
        final Uri tree;
        /** The filesystem path of the tree's root. */
        final String root;
        /** The folder files are meant for. */
        final String dir;

        Target(Uri tree, String root, String dir) {
            this.tree = tree;
            this.root = root;
            this.dir = dir;
        }
    }

    private static final Object LOCK = new Object();
    private static int pendingId = -1;
    private static int pendingKind;
    private static String pendingName;
    private static int counter;
    private static final Map<String, Target> TARGETS = new HashMap<String, Target>();
    private static final Map<String, Uri> SAVES = new HashMap<String, Uri>();

    private Storage() {
    }

    // ------------------------------------------------------------------ pickers

    /**
     * Opens a picker. {@code extensions} (without dots) narrow what a file picker shows, as far
     * as every one of them has a MIME type; {@code name} is the suggested name of a file to
     * write.
     */
    public static void start(final Activity activity, final int id, final int kind,
                             String[] extensions, boolean multiple, String name) {
        final Intent intent;
        if (kind == FOLDER) {
            intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
            intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
                    | Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                    | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
        } else if (kind == SAVE) {
            intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
            intent.addCategory(Intent.CATEGORY_OPENABLE);
            intent.setType(mimeFor(name));
            intent.putExtra(Intent.EXTRA_TITLE, name);
        } else {
            intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            intent.addCategory(Intent.CATEGORY_OPENABLE);
            intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, multiple);
            Set<String> mimes = new LinkedHashSet<String>();
            for (String extension : extensions) {
                String mime = MimeTypeMap.getSingleton()
                        .getMimeTypeFromExtension(extension.toLowerCase());
                if (mime == null) {
                    // Some extension has no MIME type: offer everything.
                    mimes.clear();
                    break;
                }
                mimes.add(mime);
            }
            intent.setType("*/*");
            if (!mimes.isEmpty()) {
                intent.putExtra(Intent.EXTRA_MIME_TYPES, mimes.toArray(new String[0]));
            }
        }
        int stale;
        synchronized (LOCK) {
            stale = pendingId;
            pendingId = id;
            pendingKind = kind;
            pendingName = name;
        }
        if (stale >= 0) {
            // A second dialog replaces the first, which can no longer be answered.
            deliver(stale, null);
        }
        sweep(activity);
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    activity.startActivityForResult(intent, REQUEST);
                } catch (Throwable error) {
                    synchronized (LOCK) {
                        if (pendingId == id) {
                            pendingId = -1;
                        }
                    }
                    deliver(id, "E" + describe(error));
                }
            }
        });
    }

    /**
     * Called by the activity for every result; true when it was a picker's. Returns at once:
     * resolving the documents (copies included) happens on a worker thread.
     */
    public static boolean onActivityResult(final Context context, int requestCode, int resultCode,
                                           final Intent data) {
        if (requestCode != REQUEST) {
            return false;
        }
        final int id;
        final int kind;
        final String name;
        synchronized (LOCK) {
            id = pendingId;
            kind = pendingKind;
            name = pendingName;
            pendingId = -1;
        }
        if (id < 0) {
            return true;
        }
        if (resultCode != Activity.RESULT_OK || data == null) {
            deliver(id, null);
            return true;
        }
        final Context app = context.getApplicationContext();
        new Thread(new Runnable() {
            @Override
            public void run() {
                String payload;
                try {
                    payload = "O" + resolve(app, kind, name, data);
                } catch (Throwable error) {
                    payload = "E" + describe(error);
                }
                deliver(id, payload);
            }
        }, "aulos-storage").start();
        return true;
    }

    private static void deliver(int id, String payload) {
        nativeResult(id, payload);
    }

    private static String resolve(Context context, int kind, String name, Intent data)
            throws IOException {
        if (kind == FOLDER) {
            Uri tree = data.getData();
            if (tree == null) {
                throw new IOException("no folder was returned");
            }
            try {
                context.getContentResolver().takePersistableUriPermission(tree,
                        Intent.FLAG_GRANT_READ_URI_PERMISSION
                                | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
            } catch (SecurityException error) {
                // The folder stays usable until the app restarts.
            }
            String path = documentPath(context, tree);
            if (path == null) {
                throw new IOException("this folder is not on the device's storage");
            }
            return path;
        }
        if (kind == SAVE) {
            Uri uri = data.getData();
            if (uri == null) {
                throw new IOException("no file was returned");
            }
            String display = displayName(context, uri);
            File dir = scratch(context, "saf-save");
            File staged = new File(dir, display != null ? display : fileName(name));
            synchronized (LOCK) {
                SAVES.put(staged.getPath(), uri);
            }
            return staged.getPath();
        }
        List<Uri> uris = new ArrayList<Uri>();
        if (data.getClipData() != null) {
            for (int i = 0; i < data.getClipData().getItemCount(); i++) {
                uris.add(data.getClipData().getItemAt(i).getUri());
            }
        } else if (data.getData() != null) {
            uris.add(data.getData());
        }
        StringBuilder paths = new StringBuilder();
        for (Uri uri : uris) {
            if (paths.length() > 0) {
                paths.append(SEPARATOR);
            }
            paths.append(openablePath(context, uri));
        }
        return paths.toString();
    }

    /** The file's own path when this app can open it, else a copy in the cache directory. */
    private static String openablePath(Context context, Uri uri) throws IOException {
        String path = documentPath(context, uri);
        if (path != null && canOpen(new File(path))) {
            return path;
        }
        String display = displayName(context, uri);
        File target = new File(scratch(context, "saf-picked"),
                display != null ? display : "document");
        InputStream in = context.getContentResolver().openInputStream(uri);
        if (in == null) {
            throw new IOException("cannot open " + uri);
        }
        try {
            copy(in, new FileOutputStream(target));
        } catch (IOException error) {
            target.delete();
            throw error;
        }
        return target.getPath();
    }

    // ------------------------------------------------------------------ writes

    /**
     * Where to write files meant for {@code dir}: {@code null} to write there directly, or a
     * staging directory when the app has no write access to it but holds a persisted tree grant
     * that covers it. Finish every file written there with {@link #commitFile}.
     */
    public static String redirectDir(Context context, String dir) {
        if (writable(new File(dir))) {
            return null;
        }
        Uri best = null;
        String bestRoot = null;
        for (UriPermission grant : context.getContentResolver().getPersistedUriPermissions()) {
            Uri tree = grant.getUri();
            if (!grant.isWritePermission() || !DocumentsContract.isTreeUri(tree)) {
                continue;
            }
            String root = documentPath(context, tree);
            if (root != null && covers(root, dir)
                    && (bestRoot == null || root.length() > bestRoot.length())) {
                best = tree;
                bestRoot = root;
            }
        }
        if (best == null) {
            return null;
        }
        File staging = new File(new File(context.getCacheDir(), "saf-out"), digest(dir));
        staging.mkdirs();
        synchronized (LOCK) {
            TARGETS.put(staging.getPath(), new Target(best, bestRoot, dir));
        }
        return staging.getPath();
    }

    /**
     * Moves {@code file}, finished inside the staging directory {@code stagedDir} handed out by
     * {@link #redirectDir}, to the same place under the folder it stands in for. Does nothing for
     * a directory that is not a staging one. Returns an error message, or {@code null}.
     */
    public static String commitFile(Context context, String stagedDir, String file) {
        Target target;
        synchronized (LOCK) {
            target = TARGETS.get(stagedDir);
        }
        if (target == null) {
            return null;
        }
        try {
            if (!covers(stagedDir, file) || file.equals(stagedDir)) {
                throw new IOException(file + " is not in " + stagedDir);
            }
            String relative = file.substring(stagedDir.length());
            String inTree = target.dir.substring(target.root.length()) + relative;
            String[] segments = inTree.split("/");
            ContentResolver resolver = context.getContentResolver();
            String leaf = segments[segments.length - 1];
            Uri parent;
            synchronized (LOCK) {
                // Parallel jobs share folders: only one may create a missing one.
                parent = DocumentsContract.buildDocumentUriUsingTree(target.tree,
                        DocumentsContract.getTreeDocumentId(target.tree));
                for (int i = 0; i < segments.length - 1; i++) {
                    if (!segments[i].isEmpty()) {
                        parent = childFolder(resolver, target.tree, parent, segments[i]);
                    }
                }
            }
            Uri document = DocumentsContract.createDocument(resolver, parent, mimeFor(leaf), leaf);
            if (document == null) {
                throw new IOException("cannot create " + leaf);
            }
            writeInto(resolver, document, new File(file));
            new File(file).delete();
            return null;
        } catch (Throwable error) {
            return describe(error);
        }
    }

    /**
     * Copies a staged file ({@code staged} came from a ACTION_CREATE_DOCUMENT result) into its
     * document, then deletes it. Returns an error message, or {@code null}.
     */
    public static String commitSave(Context context, String staged) {
        Uri document;
        synchronized (LOCK) {
            document = SAVES.remove(staged);
        }
        if (document == null) {
            return "unknown file " + staged;
        }
        try {
            writeInto(context.getContentResolver(), document, new File(staged));
            new File(staged).delete();
            return null;
        } catch (Throwable error) {
            return describe(error);
        }
    }

    private static void writeInto(ContentResolver resolver, Uri document, File file)
            throws IOException {
        OutputStream out = resolver.openOutputStream(document, "wt");
        if (out == null) {
            throw new IOException("cannot write " + document);
        }
        copy(new FileInputStream(file), out);
    }

    /** The folder called {@code name} in {@code parent}, created when missing. */
    private static Uri childFolder(ContentResolver resolver, Uri tree, Uri parent, String name)
            throws IOException {
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(tree,
                DocumentsContract.getDocumentId(parent));
        Cursor cursor = resolver.query(children, new String[] {
                DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_MIME_TYPE}, null, null, null);
        if (cursor != null) {
            try {
                while (cursor.moveToNext()) {
                    if (name.equals(cursor.getString(1))
                            && DocumentsContract.Document.MIME_TYPE_DIR.equals(cursor.getString(2))) {
                        return DocumentsContract.buildDocumentUriUsingTree(tree,
                                cursor.getString(0));
                    }
                }
            } finally {
                cursor.close();
            }
        }
        Uri created = DocumentsContract.createDocument(resolver, parent,
                DocumentsContract.Document.MIME_TYPE_DIR, name);
        if (created == null) {
            throw new IOException("cannot create the folder " + name);
        }
        return created;
    }

    // ------------------------------------------------------------------ helpers

    /**
     * The filesystem path of a document or tree URI of the external storage or Downloads
     * provider, {@code null} for any other provider.
     */
    static String documentPath(Context context, Uri uri) {
        String id;
        if (DocumentsContract.isTreeUri(uri)) {
            id = DocumentsContract.getTreeDocumentId(uri);
        } else if (DocumentsContract.isDocumentUri(context, uri)) {
            id = DocumentsContract.getDocumentId(uri);
        } else {
            return null;
        }
        String authority = uri.getAuthority();
        if (EXTERNAL_STORAGE.equals(authority)) {
            int colon = id.indexOf(':');
            String volume = colon < 0 ? id : id.substring(0, colon);
            String relative = colon < 0 ? "" : id.substring(colon + 1);
            String base;
            if ("primary".equals(volume)) {
                base = Environment.getExternalStorageDirectory().getPath();
            } else if ("home".equals(volume)) {
                base = new File(Environment.getExternalStorageDirectory(), "Documents").getPath();
            } else {
                base = "/storage/" + volume;
            }
            return relative.isEmpty() ? base : base + "/" + relative;
        }
        if (DOWNLOADS.equals(authority) && id.startsWith("raw:")) {
            return id.substring("raw:".length());
        }
        return null;
    }

    /** Whether {@code path} is {@code root} or lies below it. */
    private static boolean covers(String root, String path) {
        return path.equals(root) || path.startsWith(root.endsWith("/") ? root : root + "/");
    }

    private static boolean canOpen(File file) {
        if (!file.isFile()) {
            return false;
        }
        try {
            new FileInputStream(file).close();
            return true;
        } catch (IOException error) {
            return false;
        }
    }

    /** Whether files can be created in {@code dir}, which is created when missing. */
    private static boolean writable(File dir) {
        dir.mkdirs();
        if (!dir.isDirectory()) {
            return false;
        }
        File probe = new File(dir, "aulos-write-test-" + System.nanoTime() + ".flac");
        try {
            boolean created = probe.createNewFile();
            return created;
        } catch (IOException error) {
            return false;
        } finally {
            probe.delete();
        }
    }

    private static String displayName(Context context, Uri uri) {
        Cursor cursor = null;
        try {
            cursor = context.getContentResolver().query(uri,
                    new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null);
            if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) {
                return fileName(cursor.getString(0));
            }
        } catch (RuntimeException error) {
            // The provider does not name its documents.
        } finally {
            if (cursor != null) {
                cursor.close();
            }
        }
        return null;
    }

    private static String fileName(String name) {
        String clean = name == null ? "" : name.replace('/', '_').trim();
        return clean.isEmpty() ? "document" : clean;
    }

    private static String mimeFor(String name) {
        int dot = name == null ? -1 : name.lastIndexOf('.');
        if (dot >= 0) {
            String mime = MimeTypeMap.getSingleton()
                    .getMimeTypeFromExtension(name.substring(dot + 1).toLowerCase());
            if (mime != null) {
                return mime;
            }
        }
        return "application/octet-stream";
    }

    /**
     * A new, empty directory below {@code kind}. Picked files live in the app's files directory:
     * the library and the queue keep referring to those copies, so they must outlast the cache
     * sweeps.
     */
    private static File scratch(Context context, String kind) throws IOException {
        int n;
        synchronized (LOCK) {
            n = ++counter;
        }
        File root = "saf-picked".equals(kind) ? context.getFilesDir() : context.getCacheDir();
        File dir = new File(new File(root, kind),
                System.currentTimeMillis() + "-" + n);
        if (!dir.mkdirs()) {
            throw new IOException("cannot create " + dir);
        }
        return dir;
    }

    /** Deletes what earlier save dialogs left in the cache directory, once it is a day old. */
    private static void sweep(Context context) {
        long limit = System.currentTimeMillis() - KEEP_MS;
        File[] old = new File(context.getCacheDir(), "saf-save").listFiles();
        if (old == null) {
            return;
        }
        for (File entry : old) {
            if (entry.lastModified() < limit) {
                deleteTree(entry);
            }
        }
    }

    private static void deleteTree(File file) {
        File[] children = file.listFiles();
        if (children != null) {
            for (File child : children) {
                deleteTree(child);
            }
        }
        file.delete();
    }

    private static void copy(InputStream in, OutputStream out) throws IOException {
        try {
            byte[] buffer = new byte[64 * 1024];
            int n;
            while ((n = in.read(buffer)) > 0) {
                out.write(buffer, 0, n);
            }
        } finally {
            try {
                in.close();
            } finally {
                out.close();
            }
        }
    }

    private static String digest(String text) {
        try {
            byte[] sum = MessageDigest.getInstance("SHA-1").digest(text.getBytes("UTF-8"));
            StringBuilder hex = new StringBuilder();
            for (byte b : sum) {
                hex.append(String.format("%02x", b & 0xff));
            }
            return hex.toString();
        } catch (Exception error) {
            throw new IllegalStateException(error);
        }
    }

    private static String describe(Throwable error) {
        String message = error.getMessage();
        return message != null ? message : error.toString();
    }
}
