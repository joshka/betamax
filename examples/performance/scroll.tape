# Run from the repository root. Ten new lines every 30 ms for about nine seconds.
Output target/performance/scroll.gif
Output target/performance/scroll.png
Require python3
Set Shell "bash"
Set Theme "Aardvark Blue"
Set FontSize 18
Set Width 1200
Set Height 760
Set Framerate 60
Set TypingSpeed 0ms
Set CursorBlink false
Set WaitTimeout 60s

Hide
Type "python3 examples/performance/scroll.py"
Enter
Wait+Screen "Ready"
Show
Enter
Wait+Screen "Finished 3000 lines"
Sleep 500ms
