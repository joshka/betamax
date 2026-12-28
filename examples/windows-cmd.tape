Output examples/output/windows-cmd.gif
Output examples/output/windows-cmd.png

Require cmd

Set Shell "cmd"
Set FontSize 24
Set Columns 60
Set Rows 14

Type "ver"
Enter
Wait+Prompt
Type "dir /b crates"
Enter
Wait+Prompt
Type "echo done"
Enter
Wait+Prompt
AssertText "betamax-core"
Sleep 2s
