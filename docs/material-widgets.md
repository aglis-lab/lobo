# Material widgets: catalog coverage

Coverage of the Flutter Material 3 component catalog
(<https://docs.flutter.dev/ui/widgets/material>, 28 entries in 6 groups) plus supporting
ready-made widgets in Lobo.

**Status**: All 28 Material catalog entries are implemented and tested across desktop (CPU & GPU),
web (`wasm32`), and mobile (iOS & Android), with mouse, multi-touch, keyboard focus, modal focus
trapping, IME, animations, and semantic accessibility.

## Catalog coverage

### Actions

| Catalog entry | Lobo widget | Status | Notes |
|---|---|---|---|
| Common buttons | `ElevatedButton`, `FilledButton` (`tonal: true`), `OutlinedButton`, `TextButton` | Done | Optional `icon`, hover/press animation, disabled when `on_pressed` is `None`, semantic `Button` role + click action. |
| FloatingActionButton | `FloatingActionButton` | Done | `FabSize::Small / Regular / Large`. |
| Extended FloatingActionButton | `FloatingActionButton { label: ... }` | Done | Setting `label` renders extended pill layout. |
| IconButton | `IconButton` | Done | `Standard / Filled / FilledTonal / Outlined`. |
| SegmentedButton | `SegmentedButton`, `ButtonSegment` | Done | Single or multi selection, `empty_selection_allowed`. |

### Communication

| Catalog entry | Lobo widget | Status | Notes |
|---|---|---|---|
| Badge | `Badge` | Done | Dot or count/text label, `hidden`. |
| ProgressIndicator | `LinearProgressIndicator`, `CircularProgressIndicator`, `Spinner` | Done | Determinate and animated indeterminate modes. |
| SnackBar | `SnackBar`, `SnackBarAction`, `ScaffoldMessenger` | Done | FIFO queue with auto-dismiss timer (`ScaffoldMessenger::of(cx)`), safe-area aware, auto-installed by `App`. |
| Tooltip | `Tooltip` | Done | Hover, touch, and focus floating bubble working on focusable and non-focusable widgets. |
| Banner | `MaterialBanner` (`Banner`) | Done | Leading icon, message content, action row, divider. |

### Containment

| Catalog entry | Lobo widget | Status | Notes |
|---|---|---|---|
| AlertDialog | `AlertDialog`, `show_dialog` | Done | Click-blocking scrim, modal Tab focus trapping, Escape/Back/outside-tap dismissal, assertive live-region accessibility. |
| Bottom sheet | `BottomSheet`, `show_modal_bottom_sheet` | Done | Standard and modal sheets with drag handle, click-blocking scrim, and focus trap. |
| Card | `Card` | Done | `Elevated / Filled / Outlined`, `color`, `margin`. |
| Divider | `Divider`, `VerticalDivider` | Done | `height`/`width`, `thickness`, `indent`, `end_indent`, `color`. |
| ListTile | `ListTile`, `CheckboxListTile`, `SwitchListTile`, `RadioListTile` | Done | Leading, title, subtitle, trailing, `on_tap`, `selected`, `disabled`, plus toggleable list tile variants. |
| Expansion | `ExpansionTile`, `ExpansionPanel`, `ExpansionPanelList` | Done | Collapsible rows and controlled accordion lists. |

### Navigation

| Catalog entry | Lobo widget | Status | Notes |
|---|---|---|---|
| AppBar | `AppBar`, `SliverAppBar` | Done | Standard small app bar plus scroll-collapsing medium/large `SliverAppBar`. |
| BottomAppBar | `BottomAppBar` | Done | Bottom action bar. |
| NavigationBar | `NavigationBar`, `NavigationDestination` | Done | Indicator pill, selected icon, semantic annotations. |
| NavigationDrawer | `NavigationDrawer`, `NavigationDrawerDestination` | Done | Modal (`Scaffold::drawer` with click-blocking scrim & focus trap) or permanent in a `Row`. |
| NavigationRail | `NavigationRail`, `NavigationRailDestination` | Done | Compact and `extended: true` (256px) modes, `leading`, `trailing`. |
| TabBar | `TabBar`, `Tab`, `TabBarView` | Done | Primary & `secondary: true` styles, `is_scrollable: true` horizontal scroll support. |
| Routes | `Navigator`, `NavigatorController`, `Hero` | Done | Route stack (`push`, `push_named`, `push_replacement`, `pop`, `pop_until`), system Back handling, shared-element `Hero` transitions. |

### Selection

| Catalog entry | Lobo widget | Status | Notes |
|---|---|---|---|
| Checkbox | `Checkbox` | Done | Standard and `tristate: true` (`tri_value: Option<Option<bool>>`, indeterminate dash). |
| Chip | `Chip`, `ActionChip`, `FilterChip`, `ChoiceChip`, `InputChip` | Done | Filter, choice, action, and deletable input chips. |
| DatePicker | `CalendarDatePicker`, `DateRangePicker`, `show_date_picker`, `Date`, `DateRange` | Done | Calendar picker, date range picker, and modal dialog helper. |
| Menu | `MenuAnchor`, `MenuItemButton`, `DropdownMenu`, `PopupMenuButton`, `MenuBar`, `SubmenuButton` | Done | Outside-tap and Escape/Back dismissal, keyboard navigation, cascading menu bars. |
| Radio | `Radio` | Done | Accessible radio group selection. |
| Slider | `Slider`, `RangeSlider`, `RangeValues` | Done | Mouse/touch/keyboard dragging, divisions snapping, value label pill popup, dual-thumb range slider. |
| Switch | `Switch` | Done | Animated thumb transition + semantic `Switch` role. |
| TimePicker | `TimePicker`, `show_time_picker`, `TimeOfDay` | Done | 12h/24h input fields plus modal dialog helper. |

### Text inputs & Forms

| Catalog entry | Lobo widget | Status | Notes |
|---|---|---|---|
| TextField | `TextField`, `TextFieldVariant`, `TextInputType` | Done | Single-line & multi-line (`max_lines`, `min_lines`), caret movement (arrows, Home/End, word jumps, Up/Down), Shift/click/double-click/triple-click/drag selection, clipboard (Cmd/Ctrl+C/X/V), IME preedit & commit, soft keyboard hints, `error_text`, `helper_text`, `obscure_text`, `max_length`. |
| Form | `Form`, `FormController`, `TextValidator` | Done | Subtree field registration, inline validation errors, `validate()` and `reset()`. |
| Search | `SearchBar`, `SearchAnchor` | Done | Pill search input and live filtered suggestions dropdown. |

## Additional Ready-Made Widgets

- **Layout & Scroll**: `Row`, `Column`, `Stack`, `Positioned`, `Align`, `Center`, `SizedBox`, `Expanded`, `Flexible`, `Spacer`, `Wrap`, `Container`, `Grid` / `TaffyBox`, `ListView`, `ListViewBuilder` (virtualized), `GridView` (virtualized), `SingleChildScrollView`, `Scrollbar`, `ScrollController`, `RefreshIndicator`, `Carousel`.
- **Media, Visuals & Interaction**: `Image` (`ImageSource::{Data, PngBytes, File}` with off-thread PNG decoding), `CircleAvatar` (`Avatar`), `Opacity`, `ClipRRect`, `MouseRegion`, `GestureDetector`, `Dismissible`, `Draggable`, `DragTarget` (typed payloads via `lobo::drag`), `PointerListener`, `CustomPaint`.
- **Data & Flows**: `DataTable` (`DataColumn`, `DataRow`, `DataCell`, sortable headers), `Stepper` (`Step`).
- **Implicit Animations**: `AnimatedContainer`, `AnimatedOpacity`, `AnimatedSwitcher`, `AnimatedValue`, `AnimatedSpring`.
- **Platform & Accessibility**: `App`, `Scaffold`, `Theme`, `MediaQuery`, `SafeArea`, `Overlay`, `ModalBarrier`, `Semantics`.
