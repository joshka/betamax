# Resize a program gradually, like dragging the window's corner. Run from the Betamax checkout
# root, after building the program:
#   cargo build --manifest-path examples/resize-demo/Cargo.toml \
#     --target-dir examples/resize-demo/target
Output examples/output/resize.gif

Set Shell "examples/resize-demo/target/debug/resize-demo"
Set WindowTitle "Services"
Set Columns 104
Set Rows 22
Set WaitTimeout 5s

Hide
Wait+Screen "Events"
Show
Sleep 1s

# The events go first, then the chart moves under the services.
Resize 72 22 duration: 900ms
AssertText "medium"
AssertAbsent "Events"
Sleep 700ms
Resize 42 22 duration: 900ms
AssertText "narrow"
Sleep 700ms

# Without room for both, only the services stay.
Resize 30 11 duration: 700ms
AssertAbsent "Requests per second"
Screenshot examples/output/resize-small.png
Sleep 1s

Resize 104 22 duration: 1200ms
AssertText "Events"
Sleep 1500ms
