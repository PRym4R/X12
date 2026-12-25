# Experimental window policy channel

The compositor owns surfaces, lifetime, input delivery and bounds checks.
The manager decides what happens when the user presses a subscribed window.
XWM2 also places new windows. The interface does not yet cover
resizing, decorations, keyboard shortcuts or a complete list of windows.

## Trying the example

In the diskless QEMU guest, press F2 and click a title bar. The first click
moves a panel to the left edge and the next moves it to the right. F2 returns
to built-in dragging. The location and focus persist across replacement.

On Linux, run from the project root after building the workspace.

```sh
gcc -Wall -Wextra -Werror examples/dockwm.c -o target/dockwm
target/debug/x12-server --listen ./fresh-dir --input-stdin ./target/dockwm
```

The operator selects an executable from the startup list by typing wm 1,
wm 2 and so on. Use wm 0 for built-in policy and status to see the selected
mode. Status only changes on switch or detected failure. GUI clients cannot
launch managers through the public socket. Only supply trusted executables.
They run under the server account without sandboxing. Keep diagnostics on
stderr. For an automated example run python3 tests/manager.py.

## XWM1 wire contract

A private Unix stream connects the child stdin and stdout to the server.
The child writes four ASCII bytes XWM1 and flushes within two seconds.
A failed handshake leaves the previous manager selected. Switching releases
active drags. The old process is terminated and reaped.

Each press request contains twelve big-endian u32 words in this order.

| Words | Meaning |
| --- | --- |
| 0 | Request sequence |
| 1, 2 | Owner namespace and window ID |
| 3, 4 | Current window x and y |
| 5, 6 | Window width and height |
| 7, 8 | Click x and y relative to the window |
| 9 | Draggable title height |
| 10, 11 | Display width and height |

The reply contains four big-endian u32 words giving the same sequence,
flags, new x and new y. Flags are focus (1), raise (2) and start drag (4).
Dragging requires focus and a title press. Geometry must fit the display.
The server delivers content clicks in the original local coordinates.

One decision is outstanding at a time. A failed exchange, malformed reply
or response timeout (250 ms) selects built-in policy for the current press.
The display lock is released during IPC. The server checks the hit target
again before applying a decision and drops stale presses. Slow managers
can delay input processing while the server waits for a reply.

## XWM2 initial placement

A manager opts in by sending XWM2 instead of XWM1 at startup. Every request
then has an extra leading big-endian u32 with value 1 for a press or 2 for
initial placement. The remaining twelve words and the 16-byte reply keep
their XWM1 layout. Press behavior is unchanged. A legacy manager receives
only the original press packets.

For placement the server supplies the proposed origin, dimensions and
screen bounds. Local click coordinates and title height are zero. The reply
must echo the sequence, set flags to zero and place the whole window on
screen. The manager cannot change its size, focus or owner in this exchange.
The server validates the original request before contacting a manager.
Failure or invalid placement disables that manager and retains the valid
client origin on this request. Existing windows keep their positions.
The server serializes decisions and manager changes without holding the
display lock across the exchange.

DockWM places new windows flush right. In QEMU, focus a panel, press F5
and click a swatch. F5 closes the picker. Refocus the panel and switch
managers with F2 before reopening to compare placement.

## XWM3 title decisions

This experimental local manager interface keeps XWM2 packet sizes. Send
XWM3 at startup. Operations 1 and 2 retain their meanings. Presses in an
opted-in title area use operation 3 for close and minimize support or 4
when maximize/restore is also available. Eligibility requires mask bit 32,
at least 18 title rows and width at least 54. Operation 4 requires bit 4.
The entire title is sent, including the coordinates of painted controls.

The manager may return an ordinary press decision, including zero flags
with the unchanged origin to suppress a title action. Alternatively, echo
the sequence and return action 8 (request close), 9 (minimize), or 10
(toggle maximize, operation 4 only), with both coordinate words zero.
The server checks the hit, generation and current eligibility after IPC.
Stale decisions are dropped. On failure or invalid action for a current
hit, the server detaches the manager and applies built-in handling.

DockWM uses 16-pixel slots starting at local x=4. Other managers can
choose different actions. The server still paints fixed icons and handles
thumbnail clicks. XWM1 and XWM2 retain built-in button handling.

## XWM4 layout experiment

XWM4 uses XWM2 placement and press behavior, including built-in controls.
It is a separate experiment from XWM3. The operator command `arrange`
requests one layout. XWM4 has no automatic lifecycle notifications.

For operation 5 the 13 big-endian u32 words are opcode, sequence, count,
eight zeros, display width and height. The reply echoes the sequence once,
then sends count rectangles (x, y, width, height) in bottom-to-top stack
order. Only presented, visible, resize-enabled, non-maximized windows
participate. The manager gets no pixels or window identities. The example
supports up to 128 windows (eight local clients with sixteen windows each).

The server refuses requests during pending resizes. It checks generations,
order, title heights and bounds before applying any rectangle. Same-sized
windows move immediately. Otherwise the client receives a resize proposal
and the origin changes on matching Present. Completion is per window.
An undeliverable event can leave a partial layout. In the Unix input
backend a pending proposal blocks automatic layout for up to two seconds
plus scheduling and manager delays. The worker then excludes that window
and discards its old layout origin. The current frame remains visible.
A matching late Present can still commit the size and rejoin layout.
Changing the resize subscription or destroying the window cancels as usual.

## XWM5 automatic layout

The local stdin-controlled server accepts XWM5 as an opt-in variant of
XWM4. Operation 6 replaces operation 5. The same header is followed by
count big-endian u64 generation IDs in stack order. IDs are opaque,
display-local and never reused during a server run. They confer no
authority. The reply format is unchanged. For an empty set, echo just
the sequence. The example uses only the order and count.

A worker requests a fresh snapshot after manager attachment and when the
ordered eligible set changes, including client disconnect. Intermediate
changes may coalesce. Outstanding resizes defer the next snapshot until
the affected clients present or leave the set. Repainting alone does
not trigger manager IPC for an unchanged list. Manual arrange still
forces a request. A failed request detaches the manager on transport
or sequence error. A stale layout is discarded.

Run `python3 tests/dwm.py` after `cargo build` on Linux. The test compiles
[the adapter](../examples/dwm-x12/main.c) using GCC. It uses the original
tile and nexttiled functions from [dwm 6.5](https://dl.suckless.org/dwm/dwm-6.5.tar.gz)
with the [upstream license](../examples/dwm-x12/LICENSE). The adapter
supplies a single monitor, one master at 55%, no borders and no floating
clients. Tags, key bindings, the bar and Xlib event handling are omitted.

## Private QEMU decorator

The diskless demo starts the trusted [decorator](../examples/decor.c)
over a private socket pair. This interface is local to the demo.
Normal application connections have no access to it. The helper runs
under the server account and can read minimized window contents.

Each request is four little-endian u32 values. Operation 1 sends strip
width, title height and a restore flag. The reply has one RGB word per
pixel with an action in the upper byte (0 inert, 1 close, 2 hide, 3
maximize or restore). Operation 2 sends window width, height and zero,
followed by the hidden frame. The reply is a 48 by 30 RGB preview.

The server caches replies per window and checks generation and rendering
parameters after IPC. A new hidden frame invalidates its preview.
Display locking excludes helper I/O. A failed helper leaves cached
sprites usable but new sprites unavailable until demo restart. The
render loop waits synchronously on cache misses. Legacy managers retain
the original button mapping outside the graphical demo. DockWM uses
its own XWM3 decisions. Operation 3 requests startup configuration with three zero arguments.
The helper returns 256 key entries (action, signed dx, signed dy, flags)
and thirteen (x, y) origins for 48 by 30 shelf regions. Five trailing u32
words specify minimum width, minimum height, resize grip size, title
press flags and content press flags. The server validates these values
and applies them locally during gestures. A zero grip disables corner
resizing. Existing windows smaller than a minimum may retain their size. Actions 0 through
6 mean pass, cancel, switch manager, resize, move, restore and deliver key.
Flag 1 reserves a shortcut before focused keyboard delivery. Flag 2 enables
repeat. The server retains the configuration if the helper exits.

Operation 4 requests focus feedback using width, height and title height
with mode in the high 16 bits (0 normal, 1 resize preview, 2 resize grip).
The reply contains sixteen relative (x, y, width, height, RGB) rectangles.
Zero-area entries are unused. The server checks bounds, applies the
window origin and composites the result. The same shelf coordinates drive
drawing and hit testing. Headless legacy managers retain fixed shelf slots.

## Unmanaged local input

With --input-stdin, use `wm none` to detach both external and built-in
management. This differs from `wm 0`, which selects compatibility policy.
Status reports WM none. A press focuses the window without raising it
and routes subscribed pointer input across its entire surface, including
any legacy title and corner regions. No button actions, keyboard resizing
or placement overrides apply. Background presses clear focus.

Detaching ends gestures, exposes hidden windows and forgets saved restore
positions. Existing geometry, client frames and outstanding resize proposals
survive. A matching Present may still complete a proposed size. New manager
placement only applies to subsequent creates. Run python3 tests/unmanaged.py
to exercise live attachment, replacement and detachment with two clients.

## Unix session administration

With --input-stdin, the trusted operator can issue `kick ID` using the
decimal namespace returned by Setup. This command is unavailable on the
application wire. "Disconnect requested" means socket shutdown started.
The session worker frees owned resources on exit. An unregistered ID
returns "Unknown session". Admission counts up to eight sessions, keeping
each slot until both the reader and writer exit. There is no automatic
session resumption. The socket directory is private to the server account.
Applications under that account are not independently authenticated.

Linux x86-64 also supports --approve-stdin in place of --input-stdin.
The server queries SO_PEERCRED on the accepted Unix socket. It reports
the peer PID, UID and GID and assigns a one-shot request ID before reading
Setup. The ID becomes the namespace on admission. Both protocol profiles
use this same gate. The operator has 15 seconds to issue allow ID or deny ID.
An approval takes one of eight active slots. A full display rejects the
request. At most eight pending requests may wait separately. Denial,
expiry or operator EOF closes pending sockets. EOF prevents new admissions
but leaves approved sessions running. Approved means the socket is
registered for kick, even if Setup has not arrived yet.

Authorization applies to one connected socket. Credentials describe the
connecting process, which may be an SSH relay. They do not establish a
remote application's identity or the identity of a later FD recipient.
Use a trusted operator and private transport. Reconnects need a new grant.

On the Unix input backend the per-session queue holds 64 frames. Replies
wait for space. If input cannot be enqueued, both socket directions are
shut down. Socket writes use a five-second timeout per blocking operation.
The Linux test tests/isolation.py samples process RSS during a 512-request
readback burst. Its 16 MiB growth threshold is a regression check on this
workload, not an enforced process memory quota.
