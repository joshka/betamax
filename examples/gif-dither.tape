Output examples/output/gif-dither.gif
Require bash

Set Shell "bash"
Set Width 640
Set Height 300
Set FontSize 18
Set Padding 20
Set Margin 12
Set Framerate 30
Set TypingSpeed 40ms
Set CursorBlink false
# These gradients have more colors than a GIF's 256; dithering smooths the bands.
Set GifDither On

Hide
Type@0ms "PS1='$ '; clear"
Enter
Type@0ms "g() { for y in 0 1 2 3 4 5; do for x in {0..51}; do printf '\e[48;2;%d;%d;%dm ' $((x*5)) $((y*40)) $((255-x*4)); done; printf '\e[0m\n'; done; }; clear"
Enter
Show

Type "g"
Enter
Sleep 2s
