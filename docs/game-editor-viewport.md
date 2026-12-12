# Plan: Lobo as a Game-Engine Editor with an Embedded Viewport

Status: **Draft / proposal** · Owner: TBD · Last updated: 2026-12-12

## 1. Goal and key decisions

Build a game-engine editor UI with Lobo (hierarchy, inspector, asset browser, console, toolbar)
around **live viewports** of our own engine: a Bevy-derived engine with C# scripting.

| Decision | Choice | Why |
|---|---|---|
| Where the engine runs | **In the editor process**, on its own thread(s) | Lowest latency, zero-copy frames, direct access to the world; what Unity and Unreal do |
| How frames reach Lobo | **Shared `wgpu::Device`**; the engine renders into a texture that Lobo composites | Both sides already use wgpu, so no readback and no cross-process texture sharing |
| What a viewport is | **Texture + input contract** (§3), independent of engine internals | The widget can be built now, before the engine is ready |
| Scene (edit) view vs Game view | **Same widget**, different camera and different input consumer | Editor-only features (gizmos, picking, grid) live in an engine-side **editor plugin** (§4) |
| Other engines / crash isolation | **Later phase**: the same contract carried over IPC (§10) | Keeps the door open without slowing v1 |

---

## 2. How existing engines do it (summary)

| Engine | Game location | How pixels reach the editor | Edit-mode features (gizmos etc.) |
|---|---|---|---|
| **Unreal** | Same process; *Play In Editor* duplicates the `UWorld` | `SViewport` + `FViewportClient` → render target → Slate | `FEditorViewportClient` + editor modes, in-engine, editor-only modules |
| **Unity** | Same process; Play Mode runs the player loop in the editor | Scene/Game views render to `RenderTexture` | `Handles`/`Gizmos` APIs, editor-only assemblies (`UnityEditor`) |
| **Godot 4.4+** | Separate process for the running game | Embedded game window / shared layer | Editor scene view is the editor's own in-process viewport with `EditorPlugin` gizmos |
| **Bevy** (editor WIP) | Same app | Camera → `RenderTarget::Image` → UI | `bevy_gizmos`, `bevy_picking`, community transform-gizmo crates |
| **ImGuizmo** (lib) | n/a | n/a | Gizmos drawn as a **2D overlay** from camera matrices, engine-agnostic |

Common pattern: **the viewport is a render target shown in the UI. Edit-mode features are
editor-only engine code that the shipped runtime never includes.**

---

## 3. The viewport contract

The viewport widget knows nothing about Bevy, C#, or gizmos. It only exchanges these:

| # | Direction | Item | Notes |
|---|---|---|---|
| 1 | Engine → Lobo | **Texture** (`wgpu::Texture` on the shared device) + format | Ring of 2–3 textures so the engine never writes the one being sampled |
| 2 | Engine → Lobo | **Frame-ready wake-up** | Re-composites only the viewport rect; **no widget rebuild** per game frame |
| 3 | Lobo → Engine | **Input events** | Key down/up with physical scancode, all mouse buttons, wheel (x/y), raw mouse motion, text/IME, focus in/out; coordinates in viewport-local physical px |
| 4 | Lobo → Engine | **Size + scale** | Debounced on resize; the engine reallocates targets |
| 5 | Engine → Lobo | **Cursor requests** | Cursor shape, hide/show, pointer lock/confine |
| 6 | Engine → Lobo | *(optional)* **Frame metadata** | Frame number, camera view/projection matrices, so Lobo overlays (labels, view cube, ImGuizmo-style handles) line up exactly with the displayed frame |

This contract is **stable regardless of how the engine changes**. Engine refactors (new renderer
passes, ECS changes, C# runtime changes) stay behind the engine's implementation of the source
trait. The contract only changes if we add capabilities (e.g. HDR formats, gamepad forwarding),
and those are additive.

```rust
/// Implemented by the engine adapter (and by test/mock sources).
pub trait ViewportSource: Send + Sync + 'static {
  /// Latest completed frame, if any (texture + metadata). Called on the render thread.
  fn latest_frame(&self) -> Option<ViewportFrame>;
  /// Lobo → engine. Called on the UI thread; must not block (push to a channel).
  fn send_input(&self, event: ViewportInput);
  fn resize(&self, width_px: u32, height_px: u32, scale: f32);
  /// Engine → Lobo requests (cursor, lock), drained by the widget each tick.
  fn poll_requests(&self, out: &mut Vec<ViewportRequest>);
  /// Registers the waker Lobo uses for "frame ready" (contract item 2).
  fn set_waker(&self, waker: ViewportWaker);
}
```

---

## 4. Edit-mode viewport vs gameplay viewport

Both are the same `ViewportView` widget. The difference is **which camera renders** and **which
systems consume the forwarded input**:

```mermaid
flowchart TB
  subgraph Lobo["Lobo editor UI thread"]
    SV["ViewportView: Scene"]
    GV["ViewportView: Game"]
    PANELS["Hierarchy / Inspector / Console / Undo stack"]
  end
  subgraph Engine["Engine thread: one Bevy App"]
    subgraph EP["Editor plugin: editor builds only"]
      ECAM["EditorCamera fly/orbit"]
      PICK["Picking: bevy_picking"]
      GIZ["Transform gizmos, grid, selection outline, light/camera icons, collider debug"]
    end
    subgraph RT["Runtime: ships in the game"]
      GAME["Gameplay systems + C# scripts"]
      GCAM["Game cameras"]
    end
  end
  SV -- "input when editing" --> EP
  GV -- "input when playing" --> RT
  ECAM -- "texture A" --> SV
  GCAM -- "texture B" --> GV
  EP -- "selection / transform changed events" --> PANELS
  PANELS -- "commands: select, set property, play/stop, undo" --> Engine
```

### 4.1 Where each edit-mode feature lives

| Feature | Lives in | Reason |
|---|---|---|
| Editor camera (fly/orbit/focus-selected) | Engine editor plugin | Needs scene bounds, smooth movement on the engine clock |
| Object picking (click to select) | Engine editor plugin | Raycasts against meshes/colliders |
| Move/rotate/scale gizmos | Engine editor plugin (**recommended**) | Precise hit testing in 3D, snapping against scene geometry, consistent with picking. *Alternative:* Lobo 2D overlay (ImGuizmo-style) using contract item 6; engine-agnostic but needs exact matrix/frame sync |
| Grid, selection outline, light/camera/audio icons, collider/navmesh debug | Engine editor plugin | Need the depth buffer / engine render passes |
| Toolbars, tool/space toggles, camera label, stats overlay, drop hints | **Lobo** widgets stacked on the viewport | Pure screen-space UI; reuses `examples/editor` strips |
| Drag-and-drop asset into scene | Lobo (drag UI) + engine (`pick` for drop point, spawn) | Split across both |
| Undo/redo | Lobo-side command stack, applied via engine commands | One history for inspector edits and gizmo drags |

### 4.2 Editor plugin vs shipped runtime

- The engine crate gets an `editor` cargo feature (or a separate `engine-editor` crate) containing
  `EditorPlugin`. Game builds never compile it.
- Editor-only entities (editor camera, gizmo meshes, icons) carry an `EditorOnly` marker and are
  excluded from scene serialization and gameplay queries.
- In edit mode, gameplay and C# systems are paused by a run condition
  (`in_state(EditorMode::Playing)`), so the world doesn't change while you edit it.

### 4.3 Play mode

1. **Play**: snapshot the edit world (`DynamicScene` / reflection serialize), unload or reload the
   C# script context, switch to `EditorMode::Playing`, route Game-view input to gameplay.
2. **Pause / Step**: freeze or advance the gameplay schedule; the Scene view can still inspect the
   live world.
3. **Stop**: restore the snapshot, return to `EditorMode::Editing`.
4. *Later option:* run play in a separate `World` / sub-app (like Unreal PIE) so the edit world
   is never touched.

### 4.4 Project layering and the dependency rule

Data flow for pixels and input:

```text
Editor (Lobo) → ViewportSource → Engine viewport → Editor runtime → Runtime
└──────────────── editor project ─────────────────────────────┘   └ ships ┘
```

Code dependencies point **one way only**, from the editor project into the runtime. The runtime
never references the editor project:

```mermaid
flowchart LR
  subgraph EditorProject["Editor project"]
    ED["Editor: Lobo UI, panels, docking"]
    VS["ViewportSource trait"]
    EV["Engine viewport adapter"]
    ER["Editor runtime: gizmos, picking, editor camera, play/stop, apply commands"]
  end
  subgraph RuntimeProject["Runtime project: ships in games"]
    RT["Runtime: Bevy fork + C# host"]
  end
  ED --> VS
  EV --> VS
  EV --> RT
  ER --> RT
  ED -. "commands / events for panels" .-> ER
```

- The **editor runtime** owns editing: moving objects, gizmos, picking, play/stop, applying
  inspector edits. It adds plugins and systems to the runtime's `App` from outside.
- The **panels** (hierarchy, inspector, console) talk to the editor runtime over the command/event
  channel. They do not go through the viewport.
- The **runtime stays slim and editor-unaware**, but it must expose generic extension points:

| The runtime must provide | Why the editor runtime needs it |
|---|---|
| Running **without owning a window** (host calls `app.update()`; cameras render to textures) | The editor owns the window; the engine viewport supplies render targets |
| **Input through an abstraction** (engine input resources + the C# input API), never raw winit/OS | The engine viewport injects forwarded input; gameplay can't tell it's embedded |
| Screen size / cursor position **per camera or viewport**, not "the primary window" | Gameplay and scripts keep working inside a resizable panel |
| **Reflection** (`bevy_reflect` + C# script fields) | Generic inspector |
| **Gateable gameplay schedules** (run conditions / states) | Edit mode freezes gameplay while editor systems run |
| **Scene serialization** (save/load/snapshot) | Saving, Play/Stop restore |
| A **plugin/schedule API** open to outside code | How the editor runtime attaches |

CI rule: build the runtime crate (and a sample game) **without** the editor project and fail if
any editor crate appears in `cargo tree`.

---

## 5. In-process architecture

```mermaid
flowchart LR
  subgraph UI["Lobo UI thread"]
    W["ViewportView widgets"]
    S["Signals: selection, inspector, play state"]
  end
  subgraph R["Lobo render thread"]
    COMP["GpuRenderer compositor"]
  end
  subgraph E["Engine threads: Bevy main + render"]
    APP["Bevy App::update loop"]
    BR["Bevy renderer"]
  end
  DEV[("Shared wgpu Instance/Adapter/Device/Queue")]
  W -- "input, resize (channel)" --> APP
  APP -- "events (channel) → signal updates" --> S
  S -- "commands (channel)" --> APP
  BR -- "render into ring texture, frame-ready" --> COMP
  BR --- DEV
  COMP --- DEV
```

- **Threads**: Lobo's UI state is single-threaded (thread-local `Signal`s). Bevy runs its own loop
  on a dedicated thread. All communication goes over channels: input/commands in, events out.
  Events are applied to signals on the UI thread.
- **Shared device**: either Lobo creates the wgpu device and passes it to Bevy via
  `RenderCreation::Manual(...)`, or Bevy creates it and passes it to Lobo. **wgpu versions must
  match exactly**: Lobo is on `wgpu = "30"` ([renderer-gpu/Cargo.toml](../renderer-gpu/Cargo.toml)).
- **GPU sync**: same queue, so GPU execution follows submission order. The texture ring (2–3)
  keeps the engine's next frame from overwriting the one Lobo is sampling, and textures are
  ref-counted so resizing can't free one that's still in use.
- **Required features**: the editor needs the GPU backend for viewports. With the CPU backend the
  viewport shows a placeholder (or an optional slow readback path).

---

## 6. Changes required in Lobo

### 6.1 Renderer

- [ ] `GpuRenderer` constructor that accepts an existing `wgpu::Instance/Adapter/Device/Queue`
      (today it calls `request_device` internally, [gpu.rs](../renderer-gpu/src/gpu.rs)), and/or
      an accessor exposing Lobo's device so it can be handed to the engine.
- [ ] `DrawCmd::External { id: TextureId, rect, fit, uv }` in `renderer/src/cmd.rs`, plus frame
      codec and `Recorder::draw_external`.
- [ ] `ExternalTextureRegistry` (`Send + Sync`) mapping `TextureId → ViewportSource`; the render
      thread samples `latest_frame()` at composite time.
- [ ] Frame-ready wake-up → new `ControlMsg::ExternalUpdated(id)` in
      [render_thread.rs](../src/render_thread.rs): damage the last-drawn rect of that id and
      re-present **without a new UI `Frame`**.
- [ ] GPU backend: textured-quad path for external textures (extend the existing image path in
      `batch.rs`), respecting clips/opacity; handle sRGB vs linear formats.
- [ ] Perf HUD: viewport fps, dropped/late engine frames.

### 6.2 Input

- [ ] Key events with **down/up**, **physical scancode**, logical key, text, repeat, modifiers.
      The current path maps winit keys to codepoints only ([runner.rs](../src/runner.rs)).
- [ ] `PointerEvent`: all buttons, horizontal scroll, line vs pixel deltas, **raw relative motion**
      (winit `DeviceEvent::MouseMotion`).
- [ ] Widget APIs: pointer capture, pointer lock/confine (winit `CursorGrabMode`), cursor visibility,
      plus a reserved escape shortcut (e.g. `Shift+F1`) to always release lock.
- [ ] Focus model: when a viewport has focus, keys go to it except a configurable set of editor
      shortcuts.
- [ ] Mirror the new events in the C ABI ([include/lobo.h](../include/lobo.h)).

### 6.3 Widget

```rust
ui!(ViewportView {
  source: scene_view_source.clone(),   // Arc<dyn ViewportSource>
  fit: ViewportFit::Stretch,           // Stretch | Letterbox(aspect) | Fixed(w, h)
  resolution_scale: 1.0,
  input: InputMode::WhenFocused,       // Never | WhenFocused | Always
  placeholder: ui!(Text { text: "Engine not running" }),
})
```

Overlays (tool strips, camera label) are composed with a normal `Stack` on top, as
[examples/editor/viewport.rs](../examples/editor/viewport.rs) already does.

### 6.4 Dockable panels (draggable panels + panel parents)

> Full design: [docking.md](docking.md). This section is a summary. Implemented in the
> `lobo::dock` module (`lobo-core/src/dock/`); `examples/editor` uses it.

Editors need panels that the user can drag, tab together, split, float, and close: Hierarchy,
Inspector, Scene, Game, Assets, Console, and so on. Prior art: Unity/Unreal editor windows,
Dear ImGui docking, `egui_dock`, VS Code.

**Concepts**

| Concept | What it is |
|---|---|
| `Panel` | A registered editor window: kind, title, icon, builder, flags (`closable`, `multi_instance`, `min_size`) |
| `PanelRegistry` | Maps panel kind → `PanelDef`. Panels are built on demand from the registry, so the layout data stays plain and serializable |
| `DockArea` (**the panel parent**) | A widget that renders one area of the layout and **accepts dropped panels**. An editor can have several (main window, floating windows, a bottom dock) |
| `DockLayout` / `DockTree` | Pure data: one `DockTree` per area, made of `Split { id, axis, children, sizes }` / `Tabs { id, panels, active }` nodes with stable ids, plus floating panels. One `Signal<DockLayout>` per app, owned by a `DockController`. Serialized to JSON to save/restore layouts |
| `DockTabs` | Tab strip of one `Tabs` node. **Tabs are the drag handles** |
| `DockSplitter` | Draggable divider between `Split` children; updates `sizes` (fractions or fixed pixels), respects `min_size` |
| Drop zones | While dragging over a `DockArea`: **center** (add as tab), **left/right/top/bottom** (split that node), and outer edges (split the whole area). Highlighted with a translucent preview |

```rust
let registry = PanelRegistry::new()
  .panel(PanelDef::new("hierarchy", "Hierarchy", |cx| ui!(Hierarchy { .. })).icon(Icons::LIST))
  .panel(PanelDef::new("scene", "Scene", |cx| ui!(ScenePanel { .. })).icon(Icons::BOX))
  .panel(PanelDef::new("game", "Game", |cx| ui!(GamePanel { .. })).icon(Icons::PLAY))
  .panel(PanelDef::new("inspector", "Inspector", |cx| ui!(Inspector { .. })).icon(Icons::SLIDERS));

// Layout presets and constructors are sketched here; see docking.md §4 for the data model.
let layout = Signal::new(DockLayout::load_or("layout.json", default_preset));

let dock = DockController::new(layout, registry)
  .on_layout_changed(|l: &DockLayout| l.save("layout.json")); // debounced, flushed on shutdown

ui!(DockArea {
  controller: dock.clone(),
  area: "main",
  accepts: |panel: &PanelId| true,      // optional filter (e.g. a toolbar dock that only takes small panels)
})
```

**Drag/drop flow**

1. Pointer down on a tab, then movement past a threshold, starts a panel drag (payload: `PanelId` +
   source `DockArea`). A ghost tab follows the cursor through the `Overlay`.
2. Each `DockArea` under the pointer computes the hovered node and zone from the pointer position
   and paints the drop preview. Areas whose `accepts` rejects the panel show no preview.
3. Drop: take the panel out of its group, insert it at the target (tab or new split, addressed by
   stable node id), then normalize once (collapse empty `Tabs`, merge single-child `Split`s).
   Dropping outside every area creates a floating panel (in-window first; separate OS windows
   later).
4. Esc cancels the drag.

**Viewport panels survive docking.** A Scene/Game panel's `ViewportSource` lives outside the widget
tree (keyed by `PanelId`), so moving a viewport to another dock only changes its size. The engine
camera and render targets are kept; only a resize is sent.

**Lobo gaps to fill**

- [ ] `Draggable`/`DragTarget` ([widgets_extra.rs](../lobo-core/src/widgets_extra.rs)) carry only a
      `String` payload and only report the final drop. Docking needs typed payloads,
      **hover enter/move/leave with pointer position**, a drag ghost, and cancel.
- [ ] Cursor overrides during drags. `CursorIcon` already has `ResizeEw`/`ResizeNs`/`Grabbing`/
      `NotAllowed`, and primary-button pointer capture already exists; middle/right-click must be
      delivered to pointer regions.
- [ ] Relayout boundaries around each panel, plus layout-only invalidation, so splitter drags
      re-layout without rebuilding panel contents.
- [ ] Floating panels: in-window via `Overlay` (P-dock), multi-OS-window later (needs multi-window
      support in the runner).
- [ ] Keyed panel identity so reparenting a panel keeps its state (scroll position, viewport source).

---

## 7. Engine-side work (our Bevy-based engine)

- [ ] `LoboViewportPlugin`: creates the render-target texture ring per viewport, implements
      `ViewportSource`, converts `ViewportInput` into Bevy input events/resources
      (`ButtonInput<KeyCode>`, `MouseMotion`, cursor position per viewport camera).
- [ ] Multi-viewport input routing: each viewport maps to one camera entity; picking uses
      viewport-local coordinates.
- [ ] `EditorPlugin` (editor feature only): editor camera, picking, transform gizmos, grid, outlines,
      icons, `EditorOnly` marker, `EditorMode` state.
- [ ] Editor command/event API over channels (same enums can be serialized later for IPC):
  - Commands: `Select(ids)`, `SetProperty{entity, path, value}`, `Spawn`, `Despawn`,
    `Play`, `Pause`, `Step(n)`, `Stop`, `SetGizmo{mode, space, snap}`, `FocusSelected`.
  - Events: `SelectionChanged`, `TransformChanged`, `HierarchyChanged`, `Log`, `Stats`.
  - Reflection: `bevy_reflect` type info → generic Lobo inspector fields.
- [ ] C#: host the runtime in-process (`hostfxr`), load user scripts into a collectible
      `AssemblyLoadContext` for hot reload; reload on Play/after compile. Catch managed exceptions
      per system and log them to the editor console.

---

## 8. Roadmap

```mermaid
flowchart LR
  P0["P0 Viewport widget + mock source (no engine needed)"] --> P1["P1 Game-grade input"]
  P1 --> P2["P2 Shared device + Bevy viewport plugin"]
  P2 --> P3["P3 Editor plugin: camera, picking, gizmos"]
  P3 --> P4["P4 Play mode + C# hot reload"]
  P4 --> P5["P5 Optional: out-of-process / other engines"]
```

| Phase | Deliverable | Exit criteria |
|---|---|---|
| **P0** (can start now) | `ViewportSource` trait, `DrawCmd::External`, registry, wake-up path, `ViewportView`; **`MockSource`**: a small wgpu renderer on Lobo's device drawing an animated test pattern/cube that echoes input | Mock renders at 60+ fps in `examples/editor`; UI rebuild count stays 0 while the mock animates; resize is flicker-free |
| **P1** | Key up/down + scancodes, raw mouse motion, pointer lock, focus model | Mock shows pressed keys; FPS-style mouse look works; lock is always escapable |
| **P2** | Shared-device constructor; `LoboViewportPlugin` in the engine | Bevy scene renders in the viewport with zero copies; two viewports (Scene + Game) at once |
| **P3** | `EditorPlugin`: editor camera, picking, gizmos, grid, outlines; hierarchy/inspector wired via commands/events; undo stack | Click to select, drag gizmo, inspector updates live, undo works |
| **P4** | Play/Pause/Step/Stop with snapshot restore; C# hot reload | Play → mutate world → Stop restores exactly; script edit reloads without restarting the editor |
| **P5** | Same contract over IPC (§10) for standalone runs or third-party engines | Optional |
| **P-dock** (parallel with P0–P2, pure Lobo) | `PanelRegistry`, `DockArea`, `DockTree`, tabs, splitters, drop zones, in-window floating, layout save/restore; `examples/editor` migrated to docking | Drag any panel into any zone; layout survives restart; dragging the Scene panel keeps the mock viewport running |

**The viewport widget does not need to wait for the engine.** P0/P1 develop against the mock
source. Because the contract (§3) is the boundary, plugging in the real engine in P2 is a new
`ViewportSource` implementation, not a widget change.

### 8.1 Proving the architecture first

The pattern is proven elsewhere (Unreal, Unity, Bevy render-to-image, `egui_dock`), but **nothing
has been proven in this codebase or with our engine yet**. Before the full phases, run short spikes
that each answer one yes/no question. Spikes S1 and S3 can kill or reshape the plan, so they go first.

| Spike | Question | Pass criteria | Est. |
|---|---|---|---|
| **S1 Shared device** | Can Lobo's `GpuRenderer` and our Bevy fork share one wgpu instance, adapter, device and queue? | Same wgpu version (Lobo: 30); Bevy started with `RenderCreation::Manual` using Lobo's device (or the reverse); both render without validation errors | 2–3 d |
| **S2 External texture** | Can Lobo composite a foreign texture every frame without UI rebuilds? | 60+ fps mock texture in a panel; widget rebuild count 0 while animating; partial-damage present | 2–3 d |
| **S3 Windowless runtime** | Can the runtime run without winit, on its own thread, driven by the editor? | Bevy `App` without `WinitPlugin`, manual `update()` loop, camera → texture, injected input moves a test entity; the gameplay code is unchanged | 2–3 d |
| **S4 Dependency rule** | Can the editor runtime edit the world purely from outside? | Gizmo drag moves an entity via the editor runtime plugin; runtime + sample game build with zero editor crates in `cargo tree` | 2 d |
| **S5 C# in-process** | Can the C# host and hot reload coexist with Lobo's threads? | `hostfxr` loads scripts in a collectible `AssemblyLoadContext`; reload 20× without leaks or crashes; managed exceptions show in the console | 3 d |
| **S6 Play/Stop** | Does snapshot/restore round-trip the world? | Play, mutate, Stop → world identical to before (reflection diff is empty), including C# script fields | 2 d |
| **S7 Docking + viewport** | Can a live viewport move between dock areas without restarting its source? | Drag Scene panel across splits/tabs; source keeps its frame counter, only resize events arrive | 2 d |

The architecture counts as **proven** when S1–S4 and S7 pass. S5 and S6 validate the engine side
and can run in parallel.

---

## 9. Risks & mitigations

| Risk | Mitigation |
|---|---|
| wgpu version drift between Lobo and the Bevy fork | Pin both to one version; CI check; upgrade together |
| Bevy and Lobo contending for the same queue | Measure in P2; the engine renders at its own rate and Lobo composites the latest frame (latest-wins) |
| Native crash / infinite loop in engine or C# takes down the editor | Catch managed exceptions; watchdog for hung engine thread; autosave; P5 out-of-process "Run standalone" |
| Input conflicts with editor shortcuts | Reserved shortcut set, explicit "game has focus" indicator |
| Editor code leaking into shipped runtime | `editor` cargo feature + `EditorOnly` marker; CI builds the runtime without it |
| CPU-backend users | Placeholder or slow readback path; document that the editor requires GPU |

---

## 10. Later: out-of-process and other engines

The §3 contract is transport-independent. To run the game standalone (crash isolation) or to
embed engines that are not wgpu/in-process, carry the same messages over a socket/pipe and swap
the texture transport:

| Transport | Platforms |
|---|---|
| `IOSurface` → `MTLTexture` | macOS/iOS (Lobo already uses IOSurface in [present.rs](../src/present.rs)) |
| DXGI NT shared handle + shared fence | Windows |
| DMA-BUF / Vulkan external memory over UDS | Linux (X11 + Wayland) |
| Shared-memory RGBA ring | All (fallback) |
| Native child-window reparenting | Legacy only; editor UI cannot draw on top (Godot Win/X11, Unity `-parentHWND`) |

The editor commands/events (§7) become JSON/binary RPC, similar to the Bevy Remote Protocol or
Godot's remote debugger.

---

## 11. Open questions

1. Who creates the shared wgpu device: Lobo (pass to Bevy) or the engine (pass to Lobo)?
2. Gizmos: engine-side (recommended) or Lobo 2D overlay (ImGuizmo-style)?
3. Play mode: snapshot/restore (simpler) or separate play `World` (safer)?
4. Undo stack ownership: Lobo editor (proposed) or engine?
5. Platform priority for the editor: macOS → Windows → Linux?
6. Which wgpu version does the Bevy fork use? It must match Lobo's (`30`) for S1.
7. Docking: are separate OS windows for floating panels needed in v1, or is in-window floating enough?
