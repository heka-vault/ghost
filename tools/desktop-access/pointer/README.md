# Spoken pointer integration

Run `tools/desktop-access/pointer/run.sh` from the checkout. It uses a temporary
standalone Rust binary with fake capture declarations and strips serde derives.
Run the workspace tests when integrating to compile the actual capture adapter
and wire types. The fixture never opens a portal or an input device. Its Stop
measurement uses a simulated clock with a 1 ms cost per emergency event.
Escape down, Escape up and button up take 3 ms in that model.

## Coordinator wiring

- Add `pub mod pointer;` to `desktop/mod.rs`. Add
  `Action::Pointer(pointer::Command)` in `coordinator.rs` and
  `async fn pointer(&mut self, command: pointer::Command) -> Result<pointer::Event, pointer::Failure>`
  to `Controls`. Route `pointer::parse(core)` after the explicit Stop, pause,
  exit and reader cases and ahead of the generic numbered and named activation
  fallback. Keep notes and literal edit commands ahead of pointer parsing.
  Grid numbers use “cell five” so ordinary “five” still selects a semantic
  choice. Prefer semantic activation for named controls.
- If routing through `worker/wire.rs`, import `pointer` and add
  `Request::Pointer(pointer::Command)` and
  `Reply::Pointer(Result<pointer::Event, pointer::Failure>)`. Advance the private
  wire version for a coordinated deployment. Assign the monotonic nonzero
  request ID before crossing to the input owner. Preserve that ID on duplicate
  delivery and discard incomplete requests at worker disconnect. A replacement
  worker gets a new owner and a new portal session.
- Run `Owner<S>` in a supervisor separate from the request/vision worker, with
  one writer to the EIS connection. Call
  `command(id: u64, command: Command, scene: &Scene, now: Duration) -> Result<Event, Failure>`
  for complete commands and
  `tick(scene: Option<&Scene>, now: Duration) -> Result<Option<Outcome>, Failure>`
  on pointer/target observations and at `deadline() -> Option<Duration>`.
  Supply monotonic elapsed time and fresh observations. Missing evidence goes
  in as `None`. Observe movement and invalidation continuously during dwell.
  Use the existing local cancellation token on a priority supervisor path.
  Global Stop, route close/lock and cancellation must call
  `interrupt(reason: Interrupt) -> Outcome` before awaiting UI, speech or
  worker cleanup. Call it on worker EOF/death, portal revocation and device
  removal. A device pause that prevents release is treated as removal.
- Derive `Scene` from the focused, visible canvas and current trusted Shell
  state. Advance its revision for window identity or motion, target movement,
  scroll, animation invalidation, stacking, transform, monitor, workspace and
  session changes. Ignore Ghost's grid drawing, pointer movement and verified
  drag feedback when those leave the intended targets unchanged. Refuse
  ambiguous or occluded targets. Bound the scene to the at most two verified
  display sources in capture. Supply a compositor-observed stage pointer.
  `landmark(&Capture, &Arc<Frame>, [u32; 2], &Scene, &str) -> Option<Target>`
  checks the focused Shell handle, calls `Capture::project` on the crop-local
  pixel and checks that the projected stage point belongs to its source. Use
  `Owner::landmarks(Vec<Target>)` for the first nine locally ordered landmarks.
  Keep the spoken landmark labels as untrusted data. Say an observed cell or
  landmark number from `Event::Position`, with logical position as a fallback.
- Keep the existing semantic `Overlay::present` path. For these grid marks,
  add `overlay::show_grid(revision: &str, marks: &[pointer::Mark])` backed by
  the existing Shell `ShowOverlay(revision, json)` and `KeepOverlay(revision)`
  lease. Send each `Mark` as `{number: "<decimal>", rect: [x,y,w,h],
  highlight: false, pin: false}` with the existing overlay size setting.
  Draw cell borders and center labels in Shell stage coordinates. Acquire the
  current anchor revision and apply the same limits, noninteractive behavior
  and cancellation as semantic marks. Tear down the grid with the existing
  overlay Stop path and on stale scene. Grid refinement can narrow the drawn
  region without a screen magnifier. Hide the grid and wait for a fresh clean
  capture before resolving a pixel landmark, as required by `Capture::project`.
  Overlay visibility can advance the capture generation independently of
  the pointer target revision.

## Native Seat plan

Add the Rust crate **`reis`** in the Linux dependencies of `ghostd` and resolve
and pin its version in the workspace lockfile. It implements the libei EIS
wire protocol in Rust, can take the portal's owned socket, and avoids a new
build/link dependency on distribution libei headers and libraries. The
coordinator can implement `EisSeat: pointer::Seat` with its sender API.
The current branch supplies the trait, fake and geometry checks.

1. Keep the combined `portal::Session` as a supervisor resource. Require the
   pointer grant and the verified screen source. From `Session::remote_desktop()`
   use its bus connection, unique destination and handle to call
   `org.freedesktop.portal.RemoteDesktop.ConnectToEIS(handle, a{sv}{})`
   on `/org/freedesktop/portal/desktop`. Consume the returned owned Unix FD
   into a sender-mode EIS connection. Hold the transport selection for the
   life of the session, including a failed handshake. Any future Notify
   implementation requires a newly opened portal session and its own backend.
2. Process EIS seat/device events in the supervisor. Bind only advertised
   absolute pointer, button, scroll and keyboard capabilities that the portal
   also granted. Pick one unambiguous compatible seat and one device for each
   capability involved in an action. Wait for resumed devices. On rebind,
   revoke old targets even if numeric object IDs recur. Resolve each unique
   monitor `Source.mapping_id` to one absolute EIS region. Check logical
   region extent against Shell and the source and pass the region's EIS
   origin to `pointer::map_region`. Verify origins in a native fixture,
   including a negative stage origin. Reject duplicate mappings, mirrors,
   overlaps and unavailable evidence. Physical scale affects capture's
   projection and never multiplies the logical EIS position again.
3. Start emulation on the bound devices with the current protocol serial and
   a fresh sequence. Frame dispatched events with the monotonic EIS clock.
   Map mouse buttons to Linux evdev BTN_LEFT/BTN_RIGHT and Escape to KEY_ESC
   only where app behavior is verified. Translate each scroll unit into one
   discrete wheel step using EIS discrete scrolling. Keep an original-device
   record for held input, including if motion and buttons use distinct
   interfaces on the same seat. Split the down/up for a click into ordered
   frames, with one bounded submission and an uncertain result if partial.
   Confirm double-click timing against GNOME settings in the native fixture.
4. Implement `Seat::send` with a final scene/position check at dispatch and
   `Seat::release` without that guard. Track portal loss and EIS pause/remove
   directly. Never wait for the worker or a remote acknowledgement to send
   the emergency frame. If emergency events cannot be queued promptly, close
   the EIS socket and drop the portal session so the compositor retires the
   seat. Keep app drag cancellation separate from release and report the
   outcome as unknown on interruption. Escape is only sent where it is
   supported. The supervisor should observe the result when possible.
   An EIS frame has no transactional guard against window movement between
   the final observation and compositor dispatch. Ambiguous delivery retires
   the connection and gets no automatic replay.

## Native checks to complete

Use an isolated GNOME Wayland session with an inaccessible synthetic canvas.
Verify the EIS handshake and device teardown, source and region joins on mixed
scale and negative origins, clean overlay/capture transitions, rapid target
movement during dispatch, scroll direction, GNOME double-click recognition,
and app-specific drag cancellation. Try Stop while acquiring the origin and
while holding on the destination. Measure spoken Stop recognition through
compositor button-up and assess what the app observed. The standalone
measurement starts after recognition and covers the emergency event sequence
only. A compositor may already have delivered a click or drop when Stop arrives.
