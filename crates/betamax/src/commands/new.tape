# Recorded with Betamax: https://www.joshka.net/betamax/
Betamax {version}

# Betamax tape reference:
# https://www.joshka.net/betamax/reference/tape-reference/
#
# This file includes a compact command summary. The canonical reference documents each command's
# behavior, each setting's default value, and the current VHS differences.
#
# Betamax (put this first, on its own line):
#   Betamax <version>               Require this version of Betamax or later (e.g. Betamax 0.6)
#
# Output:
#   Output <path>.webp              Create a lossless animated WebP output
#   Output <path>.gif               Create a GIF output at the given <path>
#   Output <path>.png               Create a final-frame PNG output at the given <path>
#   Output <path>.mp4               Create an MP4 output at the given <path>
#   Output <path>.webm              Create a WebM output at the given <path>
#   Output <path>.json              Write final terminal state at the given <path>
#   Output <path>.txt|.ascii        Write a plain-text screen snapshot after each command
#   Output <dir>                    Write a numbered PNG frame sequence
#
# Require:
#   Require <string>                Ensure a program is on the $PATH to proceed
#
# Env:
#   Env <key> <value>               Set an environment variable for the recorded shell
#
# Source:
#   Source <path>.tape              Run the commands of another tape at this point
#
# Settings (put these before the first command that types, waits, or captures):
#   Set Shell <string>              Set the shell to record. Default is bash, or cmd on Windows
#   Set Environment <mode>          Default removes CI and agent variables. Inherit keeps them
#   Set Preset <name>               Set the baseline look: Default, Framed, Bare, Inset, Default-0.1
#   Set FontSize <number>           Set the font size of the terminal
#   Set FontFamily <string>         Set the font family of the terminal
#   Set Width <number>              Set the output width in pixels
#   Set Height <number>             Set the output height in pixels
#   Set Columns <number>            Size the output to fit this many columns, instead of Width
#   Set Rows <number>               Size the output to fit this many rows, instead of Height
#   Set LetterSpacing <float>       Set the font letter spacing (tracking)
#   Set Ligatures <bool>            Join characters such as => when the font can
#   Set LineHeight <float>          Set the font line height
#   Set LoopOffset <float>%         Set the starting frame offset for the GIF loop
#   Set Theme <json|string>         Set the theme of the terminal
#   Set Padding <number>            Set the padding of the terminal
#   Set Framerate <number>          Set the framerate of the recording
#   Set PlaybackSpeed <float>       Set the playback speed of the recording
#   Set WebpQuality <0-100>         Make WebP output lossy and smaller. Default is Lossless
#   Set GifDither <mode>            On smooths gradients in GIFs, in larger files. Default is Off
#   Set MarginFill <string>         Set the margin color, gradient, image path, or `transparent`.
#   Set Margin <number|string>      Set the outer margin, or "<top> <right> <bottom> <left>"
#   Set BorderRadius <number>       Set terminal border radius, in pixels.
#   Set WindowBar <string>          Set window bar type. (one of: Rings, RingsRight, Colorful, ColorfulRight)
#   Set WindowBarSize <number>      Set window bar size, in pixels. Default is 30.
#   Set WindowBarColor <#000000>    Set the window bar color
#   Set WindowTitle <string>        Set the initial title shown in the window bar
#   Set WindowTitleColor <color>    Set the title color: `auto` or #000000
#   Set WindowTitleFromTerminal <bool>
#                                   Let the recorded program change the title. Default is true
#   Set WindowBorder <number>       Set the window outline width, in pixels. 0 disables it
#   Set WindowBorderColor <color>   Set the outline color: `auto` or #000000
#   Set WindowBorderOpacity <0-1>   Set the outline opacity
#   Set Shadow <bool>               Toggle the window shadow
#   Set ShadowBlur <number>         Set the shadow blur radius, in pixels
#   Set ShadowOffset <number>       Set the vertical shadow offset, in pixels
#   Set ShadowOpacity <0-1>         Set the shadow opacity
#   Set TypingSpeed <time>          Set the typing speed of the terminal. Default is 50ms.
#   Set CursorBlink <bool>          Toggle cursor blinking in captured frames
#   Set KeyboardOverlay <mode>      Draw recent input labels over generated media
#                                   Modes: Off, Keys, Input, All
#   Set KeyboardOverlayLocation <location>
#                                   Locations: CaptionRow, TopLeft, TopRight, BottomLeft, BottomRight
#   Set MousePointer <style>        Draw the mouse pointer and clicks in recordings. Styles: Ring
#                                   (the default), Disc, Off. May change partway through a tape
#   Set MousePointerColor "<color>" Set the click marker color. Default is "#ffa61a"
#   Set WaitTimeout <time>          Set the timeout for Wait and Assert. Default is 15s
#   Set WaitPattern <regex>         Set the default regex for bare Wait commands
#
# Screenshot:
#   Screenshot <path>.webp          Capture a lossless WebP screenshot
#   Screenshot <path>.png           Capture a PNG screenshot at this point in the tape
#   Screenshot+Mouse <path>         Include the mouse pointer, and the click if one just happened
#
# State:
#   State <path>.json               Capture compact terminal text, styles, and scrollback
#
# Assert (fails the tape if the condition is not met):
#   Assertions retry until they pass or WaitTimeout expires, so they need no Wait or Sleep first.
#   @<time> replaces WaitTimeout for one assertion; @0s checks once. For AssertAbsent, @<time> is
#   how long the text must stay absent. Columns and rows are terminal cells counted from 0.
#
#   AssertText[@<time>] <text>      Require literal text on the visible screen
#   AssertAbsent <text>             Wait for text to be gone from the screen
#   AssertAbsent@<time> <text>      Require text to stay absent for all of <time>
#   AssertCells[@<time>] <column> <row> <json>
#                                   Match cells from left to right, one string per cell:
#                                   AssertCells 4 2 '["1", "5"]'
#   AssertStyle[@<time>] <column> <row> <width> <json>
#                                   Match the style of <width> cells. Omitted colors are ignored;
#                                   omitted attributes must be off:
#                                   AssertStyle 4 2 3 '{{"fg":"#7ecf91","bold":true}}'
#   AssertState[@<time>] <path>.json
#                                   Match a baseline file written by State
#   AssertExit[@<time>] <status>    Wait for the program the tape started to exit with <status>.
#                                   To check a command typed into a shell, end it with "; exit"
#
# Sleep:
#   Sleep <time>                    Sleep for <time>, such as 500ms or 2s. Bare numbers are seconds
#
# Type:
#   Type[@<time>] "<characters>"    Type <characters> into the terminal with a
#                                   <time> delay between each character
#
# Clipboard:
#   Copy "<characters>"             Copy text into the tape clipboard
#   Paste                           Paste the tape clipboard into the terminal
#
# Wait:
#   Wait[@<time>] [/regex/|text]    Wait for the current line to match
#   Wait+Line[@<time>] [/regex/|text]
#                                   Wait for the current line to match
#   Wait+Screen[@<time>] [/regex/|text]
#                                   Wait for the screen to match
#   Wait+Prompt[@<time>]            Wait for the shell to finish a command and show its prompt
#
# Keys:
#   Escape[@<time>] [number]        Press the Escape key
#   Backspace[@<time>] [number]     Press the Backspace key
#   Delete[@<time>] [number]        Press the Delete key
#   Insert[@<time>] [number]        Press the Insert key
#   Enter[@<time>] [number]         Press the Enter key
#   Space[@<time>] [number]         Press the Space key
#   Tab[@<time>] [number]           Press the Tab key
#   Left[@<time>] [number]          Press the Left Arrow key
#   Right[@<time>] [number]         Press the Right Arrow key
#   Up[@<time>] [number]            Press the Up Arrow key
#   Down[@<time>] [number]          Press the Down Arrow key
#   PageUp[@<time>] [number]        Press the Page Up key
#   PageDown[@<time>] [number]      Press the Page Down key
#   Home[@<time>] [number]          Press the Home key
#   End[@<time>] [number]           Press the End key
#   Shift+Tab[@<time>] [number]     Press Shift+Tab
#   F1[@<time>] [number]            Press a function key. Supports F1 through F25
#   ScrollUp[@<time>] [number]      Scroll the viewport up through scrollback
#   ScrollDown[@<time>] [number]    Scroll the viewport back down
#   Ctrl+<key>                      Press Control + <key> (e.g. Ctrl+C)
#   Alt+<key>                       Press Alt + <key> (e.g. Alt+F)
#   Ctrl+Alt+Shift+<key>            Press combined modifiers
#
# Mouse (columns and rows are terminal cells counted from 0):
#   MouseMove[@<time>] <column> <row> [duration: <time>]
#                                   Move the pointer, gliding there over `duration:` if given.
#                                   Moving with a button held drags
#   MouseClick[@<time>] [button] [<column> <row>]
#                                   Click Left (the default), Middle, or Right, at the cell if
#                                   given or else at the pointer (e.g. MouseClick 12 3)
#   MouseDown[@<time>] <button>     Press and hold Left, Middle, or Right
#   MouseUp[@<time>] <button>       Release a held button
#   MouseScroll[@<time>] <direction> <number>
#                                   Turn the wheel Up, Down, Left, or Right
#   Ctrl+, Alt+, and Shift+ prefixes work here too (e.g. Shift+MouseDown Left)
#
# Resize:
#   Resize <columns> <rows> [duration: <time>]
#                                   Resize the running terminal and its window, at once or over
#                                   a duration. The output size stays the same
#
# Display:
#   Caption <text>                  Show a caption below the terminal. "" clears it
#   WindowTitle <text>              Change the window bar title at this point in the tape
#   Hide                            Stop recording frames while still executing commands
#   Show                            Resume recording and capture the current terminal frame

Output {output}

Require {program}

Set Shell "{shell}"
Set Preset Default

Type "echo {greeting}"
Sleep 500ms
Enter

Sleep 5s
