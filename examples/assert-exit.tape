# Check a command's exit status: `exit` makes the shell exit with the status of the command before it.
Output examples/output/assert-exit.gif

Set Shell "bash"
Set Columns 60
Set Rows 12

Type "test -d /nonexistent; exit"
Sleep 500ms
Enter
AssertExit 1
Sleep 1s
