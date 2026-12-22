# API reference

The plugin API is defined in [WIT](https://component-model.bytecodealliance.org/design/wit.html),
the interface language of the WebAssembly Component Model. This page is the
definition itself, included from the source tree, so it cannot drift from
what the host implements.

> **Draft 0.1.** Not stable. See [Plugins](index.md) for status.

```wit
{{#include ../../../crates/azmusic-plugin-api/wit/azmusic-plugin.wit}}
```
