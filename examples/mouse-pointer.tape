# Show the mouse pointer, clicks, a drag, and the wheel. Run from the Betamax checkout root.
Output examples/output/mouse-pointer.gif
Output examples/output/mouse-pointer.webm

Require python3

Set Shell "python3 examples/fixtures/file-list.py"
Set WindowTitle "Files"
Set Width 800
Set Height 400
Set WaitTimeout 5s

Hide
Wait+Screen "ready"
Show
Sleep 300ms

# Glide to a row, so viewers can follow the pointer, then click it.
MouseMove 14 7 duration: 600ms
MouseClick
Wait+Screen "selected src/events.rs"
Sleep 700ms

# Drag another row up the list. The marker stays while the button is held.
MouseMove 14 9 duration: 300ms
MouseDown@200ms Left
MouseMove 14 3 duration: 700ms
MouseUp@600ms Left
Wait+Screen "selected src/widgets.rs"

# Scrolling draws chevrons in the wheel direction.
MouseScroll@250ms Down 1
MouseScroll@250ms Down 1
MouseScroll@700ms Down 1
Wait+Screen "showing 4 to 11"

# A right click is labeled, because its marker looks like a left click's.
MouseMove 20 5 duration: 400ms
MouseClick Right
Wait+Screen "Rename"

# Plain screenshots leave the pointer out. This one shows the click and the menu it opened.
Screenshot+Mouse examples/output/mouse-pointer.png
Sleep 1500ms
