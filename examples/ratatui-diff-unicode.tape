# Unicode selection must retain source newlines while display lines wrap.
# Fixed terminal coordinates use the pre-preset baseline.
Set Preset Default-0.1
Set Shell "bash"
Set Width 1340
Set Height 680
Set FontFamily "JetBrains Mono"
Set FontSize 24
Set LetterSpacing 0
Set Padding 20
Set Theme "Aardvark Ink"
Set TypingSpeed 0ms
Set CursorBlink false
Hide
Type "exec \"$BETAMAX_DIFF_VIEWER\" --fixture unicode --aardvark-ink"
Enter
Wait+Screen@5s "café"
Resize 50 16
Type "w"
Type "v"
Home
End
Type "c"
# A viewer that gets a key and a resize together can leave the key unread, so wait for each preview
# before resizing.
Wait+Screen "Text preview:"
Resize 250 25
# The wide footer can appear before the viewer handles "c", so wait for the preview first. Then
# wait for the footer, the last row drawn, so that State captures the full wide frame.
Wait+Screen 'Text preview: "title:'
Wait+Screen "Esc clear selection"
State target/terminal-input/unicode-title.json
# Wait for the narrow footer: a viewer that misses this resize sees no size change after the next
# one, and never redraws the cells that the narrow terminal cut off.
Resize 50 16
Wait+Screen "Arrows select"
Down
End
Type "c"
Down
End
Wait+Screen "line 3 · byte 104"
Type "c"
Wait+Screen "Text preview:"
Resize 250 25
# Only the wide preview of all three lines ends this way; the source has no closing quote.
Wait+Screen 'status=approved"'
Wait+Screen "Esc clear selection"
State target/terminal-input/unicode-selection.json
Resize 50 16
Wait+Screen "Arrows select"
AssertText "Text preview:"
Caption "Unicode source selection across wrapped display lines"
Screenshot target/terminal-input/unicode-selection.png
Type "q"
