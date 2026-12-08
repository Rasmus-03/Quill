# Default shortcuts

**Gap #24**: Word's default keys were ~135 of ~250.

Landed here, on top of the earlier batches (#330, #339, #343, Customize Keyboard
#368, Customize Ribbon and Quick Access Toolbar #379):

- Alt+F8 Macros (`tools.macros`)
- Alt+F10 Selection Pane (`arrange.selectionPane`)
- Shift+F4 Repeat Find (`edit.findNext`)
- Ctrl+Alt+Z Go Back, alongside Shift+F5 (`edit.goBack`, Windows/Linux)
- Ctrl+Alt+E Euro sign (`text.euro`, Windows/Linux)
- Alt+5 Select Table (`table.selectTable`, Windows/Linux)

The registry now binds 138 commands and 162 key combinations on
Linux/Windows. Most of Word's remaining ~250 entries are selection variants
(Shift+arrows, Ctrl+Shift+arrows) and dialog-only keys, which the caret layer
and dialogs already handle rather than the command registry.

Related: ui-parity.md
