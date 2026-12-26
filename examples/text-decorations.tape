# Show every text decoration: underline styles and colors (SGR 4 and 58), overline (SGR 53), and
# strikethrough (SGR 9). Descenders show that underlines are drawn below the text.
Output examples/output/text-decorations.gif

Require printf
Set Shell bash
Set Theme "Catppuccin Mocha"
Set Columns 32
Set Rows 8
Set FontSize 24
Set Padding 24
Set LineHeight 1.2
Set CursorBlink false
Set TypingSpeed 0ms
Env PS1 ""

Hide
Type "u() { printf '\033[%sm%s\033[0m  \033[%s;58:2::243:139:168m%s\033[0m\n' $1 $2 $1 colored-jumpy; }"
Enter
Type "clear; printf '\033[?25l'; u 4 single--jumpy; u 4:2 double--jumpy; u 4:3 curly---jumpy; u 4:4 dotted--jumpy; u 4:5 dashed--jumpy; printf '\n\033[53moverline\033[0m       \033[9mstrikethrough\033[0m\n\033[4:3;9;53;58:5:2mall together\033[0m'"
Enter
Wait+Screen /(?m)^all together/
Show
Screenshot examples/output/text-decorations.png
State examples/output/text-decorations.json
Sleep 1s
