# The Math tab

The tab emulates WordMat (the Danish mathematics add-in) with English commands.

Everything you know from WordMat — as a tab in Quill. Needs the
Maxima program (the same calculation engine WordMat uses).

## Shortcuts

| Key | Does |
|---|---|
| Alt+M | New equation at the cursor |
| Alt+B | Calculate the selection |
| Alt+L | Isolate a variable in the selection |

## Workflows

**Calculate an equation:** put the cursor in it, or select it (or part of
it), and press the button. The answer is appended with `=` in green — inside
the same equation. Re-run after editing: the old answer is replaced.

**Several variables:** a dialog asks which variable (`x`, `y`, …).
One variable is picked automatically from the parsed AST (no extra Maxima
call). Commands also take `{"var": "y"}`.

**Units:** select e.g. `5 km/h to m/s` → Convert. Danish decimal
commas work in ordinary expressions, grouping and known unary calls such as
`sin(1,5)` (`2,5` too); inside lists and multi-argument/user functions a comma
separates arguments (`[1,5]`, `f(2,5)`). In commands that take comma-separated
arguments (limits, Taylor, equation systems, graphs), put a space after a
separator that follows a number: `x^2, -2,5, 2,5` and `x+y=3, x-y=0,5`.

**Definitions:** select `g := 9.82` → Define. Used in every calculation
in the document until you delete them.

**Saved equations:** right-click an equation → Save equation. It shows up under
Formula collection → Mine. Save again to remove.

**Formula collection:** interest, quadratics and geometry — click inserts
the formula as a new equation.

## The buttons

- **Calculate** — numeric value (Exact/Decimal mode from the More group)
- **Simplify, Factor, Expand, Differentiate, Antiderivative**
- **Solve equation, Solve numeric, Isolate, Solve ODE**
- **Units, Decimal, To LaTeX**
- **Determinant, Inverse, Eigenvalues, Solve system** (write `matrix([1,2],[3,4])`)
- **Limit** (`expression, var, point`), **Taylor series** (`expression, var, point, order`)
- **Mean, Standard deviation** (`[1, 2, 3, 4]` — dotted decimals inside lists)
- **More:** Maxima command (raw Maxima), Previous result, Exact, Decimal

## Graphs

Select e.g. `x^2, -5, 5` and press **Plot graph** (the Graph group). Several
curves are separated with `;`: `x^2; 2*x+1, -5, 5`. Forms like `f(x)=x^2`
or `y=x^2` work too; `e^x` and `ln(x)` are understood. The same
constants work in calculations: a lone `e` is Euler's number and `ln` is the
natural logarithm, so `ln(e)` gives 1, `ln(x)` differentiates to `1/x`, and
`e^x = 2` solves to `x = log(2)` (or `0.693147` numerically). Without a range
-10..10 is drawn. Poles (e.g. `1/x`) become gaps in the curve, not garbage.
The graph replaces the selection as a picture (PNG).

## Installation and requirements

Quill launches the `maxima` executable from `PATH`; Maxima is not bundled. On
first launch Quill reports whether it found Maxima and, when available, shows
the detected version. If it is missing, install it and restart Quill:

| Platform | Install | Verify |
|---|---|---|
| macOS | `brew install maxima` | `maxima --version` |
| Debian/Ubuntu | `sudo apt install maxima` | `maxima --version` |
| Fedora | `sudo dnf install maxima` | `maxima --version` |
| Arch/CachyOS | `sudo pacman -S maxima` | `maxima --version` |
| Windows | Install Maxima from its official Windows distribution and add its `bin` directory to `PATH` | `maxima --version` |

The command must print a Maxima version and must be available to the same user
that starts Quill. If the command works in a terminal but Quill still reports
that it is missing, restart Quill after changing `PATH`, or launch it from an
environment containing that `PATH`. The web build does not run Maxima; use the
desktop app for calculations.

Quill keeps one Maxima process per document session. The first calculation
starts it and checks its version; later calculations reuse the process, its
loaded definitions and earlier session variables, so repeated calculations and
graphs with several curves avoid a new startup. Requests are serialized and
framed with a unique end marker, with a 30-second timeout and a cancel path. A
dead process is restarted, a new document resets the session, and a raw
`{"cmd": ...}` Maxima command runs in a fresh session afterwards so it cannot
corrupt cached state.
Document math is parsed directly into an internal syntax tree with source spans
(so syntax and policy errors show line, column and a caret in the original
text), validated against the allowlist of names and functions, and then
rendered as Maxima code. Raw `{"cmd": ...}` Maxima commands are the explicit
escape hatch and are not parsed.
Output and Unix memory limits remain in force.

Real answers are the default (solved over the reals with stock Maxima).
Experts may still point `MATHCRAFT_SOLVEREAL` at a `solvereal.mac` file for its
solver; it is GPL-licensed and never ships with the app. Raw Maxima commands
are not sandboxed and should only be used with trusted input.

## First launch

The Math tab creates itself on first launch. If deleted by accident,
it comes back on next launch.
