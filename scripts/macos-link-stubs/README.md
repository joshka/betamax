# macOS link stubs

The release archives for macOS are linked on Linux, where Apple's SDK isn't available. Zig supplies
`libSystem`, and these stubs name the framework functions Betamax uses. The binary loads the real
framework when it runs.

If a dependency starts using another function, the link fails with an undefined symbol. Add its name,
with a leading underscore, to the framework's `.tbd` file.
