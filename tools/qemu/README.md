# Diskless QEMU demo

Build inside x86-64 Debian 13 with Rust, Cargo, GCC, libc6-dev, Python 3,
cpio, gzip, xz-utils, kmod, pkg-config, libfreetype-dev and fonts-dejavu-core.
The running kernel must provide VESA fbdev,
devtmpfs, built-in AT keyboard support and xz-compressed evdev and psmouse
modules. The build needs read access to the matching kernel and modules.
From the repository root run

```sh
sh tools/qemu/build.sh
```

Copy target/qemu/kernel and target/qemu/initrd.gz to the same relative paths
on Windows. Run the following from the project root in PowerShell.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/demo.ps1 -Mode 1024x768
```

Use -Qemu with the executable path if QEMU is outside PATH. Other selectable
VESA modes are 800x600 and 1280x1024. The logical display stays 640x400.
The guest boots entirely from RAM without networking or a disk.

Click inside the SDL window to capture input. Drag a title bar to move a
panel. Click the artwork or X12 panel to toggle its palette. Arrow keys
nudge the focused panel. Ctrl+Alt+G releases the pointer. Close the QEMU window
to stop. See target/qemu/interactive.log for startup and click diagnostics.

Click a panel to focus it. An orange line marks the focused panel.
Space toggles its colors. Click the background to clear focus.
The server binds /x12/display.sock in a new private directory and launches
two instances of examples/palette.c with that socket path. Each connects
using x12_connect and handles events even while waiting for drawing replies.
The first two connections are reserved by convention for the bundled panels
in this single-user guest. Their initial Sync replies order startup.
The editor boot mode still uses pipes. The focus test checks panel colors
in QEMU scanout after mouse and keyboard events.
Panel 2 also draws the desktop background. Closing the landscape app also removes its desktop background.

Run the end-to-end focus test on Windows after building the guest.

```powershell
powershell -ExecutionPolicy Bypass -File tests/qemu_focus.ps1 -Qemu path/to/qemu-system-x86_64.exe
```
## Cursor performance check

The guest logs the first eight full redraws and first eight pointer-only
updates of each boot to the serial log. Move horizontally without dragging,
then tap the arrow keys to trigger full redraws. Each line records the bytes
written to fbdev and elapsed guest microseconds from render start through
the final write. These timings exclude host presentation and input latency.

The software cursor overlays a cached scene. Horizontal movement updates
one band of scanlines. Separate old and new bands handle large vertical
jumps. Moving windows or presenting new contents still rebuilds the scene.
Run cargo test --offline --locked to check pixel equality at three sizes.


Press F2 to toggle the [external docking manager](../../protocol/wm.md).
Click a title bar to dock left or right. Press F2 again to resume dragging.

Press F3 to shrink the focused panel and F4 to grow it. Both operations
keep the title height fixed and repaint the content in the C client.

Drag the orange grip in the lower right of a focused panel. The outline
previews its size. Release to request one redraw, or press Escape to cancel.
The upper left stays fixed. F2 also cancels the current drag.

F5 opens or closes a two-swatch picker for the focused panel. Click either
swatch to choose its palette. The default origin is (232,24). DockWM places
a newly created picker at (464,24). Closing a focused picker clears focus.
## X12 Edit

Launch the editor instead of the two palette clients with the following command.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/demo.ps1 -Editor
```

The fixed-size editor starts focused. Use F6 for US English or Russian,
Shift for uppercase, arrow keys, Home, End, Enter, Backspace and Delete.
Click to move the caret. Ctrl+S saves one UTF-8 note of up to 60,000 bytes.
Wait for SAVED before closing QEMU. Saving is manual. Closing the window discards unsaved changes.

Select text by dragging or holding Shift with arrows, Home or End.
Ctrl+Home and Ctrl+End move to the first and last document positions.
Ctrl+A selects all. Ctrl+C, Ctrl+X and Ctrl+V copy, cut and paste within
the editor process. This clipboard is separate from the host clipboard.
Ctrl+Z undoes a change. Ctrl+Y and Ctrl+Shift+Z redo it. Up to 64 changes
are kept in memory. A new edit clears the redo branch. Paste respects the
UTF-8 byte limit and preserves the selection when a replacement is too large.

The editor attaches a dedicated 1 MiB virtio disk at local-data/note.img.
This is a private note container with two alternating slots, not a filesystem.
The palette demo stays diskless. Do not attach a real disk to the editor.
Close the editor before exporting. The export script refuses to overwrite files.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/export-note.ps1
```

The default result is local-data/note.txt. Pass -Output with a fresh filename
for later exports. The image retains a previous version of the note and is
excluded from version control. Keep it private.

Build dependencies also include libfreetype-dev, pkg-config, fonts-dejavu-mono
and the matching xz-compressed virtio_blk module. The guest contains generated
glyphs and the font notice. Run tests/qemu_editor.ps1 with -Qemu pointing to
the QEMU executable to test typing, selection, clipboard, undo, redo, reload and export on a fresh disk.



## Panel controls

The red cross asks the client to close. Yellow minimizes the window into
a thumbnail at the lower left. Click the thumbnail or use F9 to restore
the most recently minimized window. Green toggles full display size and
the original geometry. Fixed-size palette pickers have only red and yellow
buttons. These controls are opt-in. X12 Edit keeps its own title bar.

Use tests/qemu_controls.ps1 to check the controls in the diskless demo.
Restart the demo to reopen a closed main panel.
