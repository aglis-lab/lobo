---
title: Text input and forms
description: TextField, validation with Form, keyboards, IME and the clipboard.
---

## Text fields

A `TextField` edits a `Signal<String>` you own, so the text is always in your state:

```rust
let name = Signal::new(String::new());

ui!(TextField {
  controller: name.clone(),
  label: "Name",
  hint: "Ada Lovelace",
  helper_text: "As it appears on your ID",
})
```

| Field | Purpose |
| --- | --- |
| `controller` | The `Signal<String>` holding the text (required) |
| `label`, `hint`, `helper_text`, `error_text` | Text around the field |
| `prefix_icon`, `suffix_icon` | Icons inside the field |
| `variant` | `TextFieldVariant::Outlined` or `Filled` |
| `obscure_text` | Hide the text (passwords) |
| `max_length` | Limit the number of characters |
| `max_lines`, `min_lines` | Multi-line editing |
| `input_type` | `Text`, `Multiline`, `Email`, `Password`, `Phone`, `Url`, ... picks the soft keyboard on mobile |
| `on_changed`, `on_submitted` | Callbacks with the new text |
| `disabled` | Read-only and greyed out |

Editing works the way users expect on every platform: arrow keys, Home and End, word jumps,
Shift-selection, double- and triple-click, dragging, Cmd/Ctrl + C, X and V, and IME composition
for languages such as Chinese, Japanese and Korean.

## Validation

Put fields in a `Form` and give each one a `validator`. `FormController::validate()` runs them
all and shows the errors under the fields:

```rust
#[derive(Widget)]
struct SignUp {
  email: Signal<String>,
}

impl Element for SignUp {
  fn build(&self, _cx: &Context) -> Option<Widget> {
    let form = FormController::new();
    let submit = form.clone();
    Some(ui!(Form {
      controller: form,
      child: Column {
        spacing: 12.0,
        children: [
          TextField {
            controller: self.email.clone(),
            label: "Email",
            input_type: TextInputType::Email,
            validator: |v: &str| (!v.contains('@')).then(|| "Enter a valid email".to_string()),
          },
          FilledButton {
            on_pressed: move || {
              if submit.validate() {
                log::info!("valid");
              }
            },
            child: Text { text: "Sign up" },
          },
        ],
      },
    }))
  }
}
```

A validator returns `Some(message)` when the value is invalid and `None` when it is fine.
`FormController::reset()` clears the errors.

## Other inputs

`Checkbox`, `Radio`, `Switch`, `Slider`, `RangeSlider`, `SegmentedButton`, the chips,
`DropdownMenu`, `SearchBar`, and the date and time pickers all follow the same pattern: pass the
current value and an `on_changed` callback that sets your signal.

```rust
let enabled = Signal::new(true);
let toggle = enabled.clone();
ui!(Switch { value: enabled.get(), on_changed: move |v: bool| toggle.set(v) })
```

## Clipboard

Text fields use the clipboard automatically. To use it yourself, call `clipboard_read()` and
`clipboard_write(text)`. On desktop it is the system clipboard, on the web
`navigator.clipboard`, and on mobile the host view's pasteboard.
