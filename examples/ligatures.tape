# Join characters into ligatures with the bundled JetBrains Mono, then move the cursor through one.
# The characters under the cursor stay separate.
Output examples/output/ligatures.gif

Require printf
Set Shell bash
Set Theme "Catppuccin Mocha"
Set Columns 32
Set Rows 5
Set FontSize 32
Set Padding 24
Set LineHeight 1.2
Set CursorBlink false
Set TypingSpeed 150ms
Set Ligatures true
Env PS1 "> "

Hide
Type@0ms "clear; printf '\033[35mfn\033[0m next(n) \033[36m->\033[0m u8 {\n  n != 0 && n <= 9\n}\n'"
Enter
Wait+Screen /(?m)^\}/
Show
Sleep 1s
Type "x ==> y"
Screenshot examples/output/ligatures.png
Sleep 1s
Left@400ms 6
Sleep 1s
