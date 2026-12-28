# CI variables are removed, so programs behave as they would for a person at a terminal.
# `Set Environment Inherit` would keep them, and `Env CI true` would set one everywhere.
Output examples/output/environment.gif

Set Shell "bash"
Set Environment Default
Set Columns 60
Set Rows 8
Env DEMO_MODE tour

Type 'echo "CI: ${CI:-not set}, DEMO_MODE: $DEMO_MODE"'
Enter
AssertText "CI: not set, DEMO_MODE: tour"
Sleep 2s
