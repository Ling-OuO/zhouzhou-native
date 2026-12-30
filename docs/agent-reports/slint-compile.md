# Slint compile review

## Scope

Reviewed the following UI sources in the current `zhouzhou-native` worktree.

- `crates/desktop-ui/src/ui.rs`
- `crates/desktop-ui/src/widgets.slint`
- `crates/desktop-ui/src/design-tokens.slint`
- `crates/desktop-ui/src/editor.slint`

The worktree already contained unrelated modified and untracked files from parallel agents. This review did not modify any source file.

## Verification

| Command | Result |
| --- | --- |
| `cargo check -p zhouzhou-desktop-ui` | Passed. Finished in 0.43s on the final run, with no warnings in that run. |
| `cargo test -p zhouzhou-desktop-ui --no-run` | Passed. Unit-test and `walkman_render` targets compiled. |
| `cargo test -p zhouzhou-desktop-ui` | Started but was stopped after extended silence while waiting in the native/render test environment. No test failure was emitted. |

The successful Slint build confirms that the Slint parser and generated Rust bindings accept the current syntax, imports, property types, callback signatures, local IDs, array model types, two-way bindings, and reactive expressions.

## Review findings

### 1. Syntax and imports

No compile-blocking syntax issue was found.

- `ui.rs` imports `DesignTokens`, the shared widgets, and `OverlayEditor` with paths accepted by the Slint compiler.
- `widgets.slint` and `editor.slint` import `DesignTokens` successfully.
- `design-tokens.slint` exports `DesignTokens` and its `length` properties are accepted by the current Slint toolchain.
- Conditional elements, `for` expressions, callback bodies, ternary expressions, numeric conversions, and string concatenation all compile.

### 2. Properties and callbacks

No property type or callback arity error was found.

- `ActionButton.enabled` is used consistently for both visual state and pointer/accessibility activation.
- `TextField.text <=> root.text` and `Field.text <=> root.text` are valid two-way chains.
- Settings fields in `ui.rs` bind to matching `string` and `bool` properties.
- Overlay editor fields bind to matching properties exposed by `OverlayDraft`.
- Callback arguments passed from queue, pending-request, library, and session rows match their declared callback signatures.
- `SaveRow.saved` and `SaveRow.reverted` are connected to the expected overlay callbacks.

### 3. Local IDs

No duplicate or unresolved local ID was found by compilation.

The IDs in `widgets.slint`, `editor.slint`, and `ui.rs` are scoped to their containing component or element tree. In particular, `touch`, `input`, `track`, `address`, `copy`, `pending-touch`, and `workflow-touch` do not conflict across their separate scopes.

### 4. Array models and iteration

The array models are type-correct and compile.

- `queue-model`, `pending-model`, `sung-model`, `library-model`, `danmaku-event-model`, statistics models, and `session-model` are declared as arrays of exported structs.
- `for row in ...` expressions access fields that exist on the corresponding struct declarations.
- The editor tab strip uses `for name[i] in [...]`, and the index is accepted as an integer for the `D.section` comparison and assignment.

The two direct indexed access groups are conditionally guarded in the current tree.

- `ui.rs:792-809` renders and acts on `pending-model[0]` only when `pending-model.length > 0`.
- `editor.slint:293-313` renders `D.stickers[D.selected]` only when `D.selected >= 0 && D.selected < D.stickers.length`.

These guards are important. Any future extraction of those child blocks into unconditional components should preserve the same bounds checks.

### 5. Reactive expressions

No invalid reactive expression was found.

- State-dependent colors, labels, visibility, enabled state, selected state, and tab content all compile.
- The conditional page branches use the same `root.tab` property and do not create unresolved references.
- The editor's dirty state is updated through the field and toggle callbacks while its values remain two-way bound to the draft.
- The token expressions such as `DesignTokens.space-6 * 2` and `DesignTokens.radius-lg` are accepted by the compiler.

## Non-blocking observations

These items are outside Slint compilation correctness but are worth keeping in the follow-up UI cleanup.

1. The token file is used by the shared widgets and editor, but `ui.rs` still contains many literal layout values such as `spacing: 14px`, `padding: 16px`, `border-radius: 16px`, and fixed control widths. This does not break compilation, but it leaves the global spacing system partially inconsistent.
2. Several card and metric layouts in `ui.rs` still use fixed heights and widths. They compiled successfully, but they should be checked at the declared minimum window size of 980 × 610.
3. The full test command did not reach a reported pass or failure because the native/render test process remained silent. The compile checks completed successfully and should be used as the reliable result for this report.

## Conclusion

No Slint compile blocker was found in the four requested files. The current code passes `cargo check -p zhouzhou-desktop-ui`. The main remaining concerns are design-token consistency and runtime/manual validation of fixed-size layouts, rather than Slint syntax, property binding, ID resolution, array typing, or reactive-expression errors.
