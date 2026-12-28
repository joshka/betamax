Output examples/output/windows-pwsh.gif
Output examples/output/windows-pwsh.png

Require pwsh

Set Shell "pwsh"
Set FontSize 24
Set Columns 60
Set Rows 14

Type "$PSVersionTable.OS"
Enter
Wait+Prompt
Type "Get-ChildItem crates -Name"
Enter
Wait+Prompt
Type "'red', 'green', 'blue' | % { $PSStyle.Foreground.$_ + $_ }"
Enter
Wait+Prompt
AssertText "betamax-core"
Sleep 2s
