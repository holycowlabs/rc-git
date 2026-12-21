---
title: "A tab coming to the front draws at half or double size: GPUI loses a background tab's backing scale"
date: 2026-12-21
category: ui-bugs
module: rc-git-app
problem_type: ui_bug
component: frontend
symptoms:
  - "After switching tabs, or opening a repository in a new tab, the window content draws at half size in the top-left with black around it"
  - "Sometimes the content draws at double size instead, showing only its top-left quarter"
  - "Seen with a 1x and a 2x display connected at once"
root_cause: third_party_bug
resolution_type: code_fix
severity: high
framework_version: "gpui-pre 0.3.11"
related_components: [gpui, appkit, nswindow-tabbing, metal]
tags: [gpui, native-tabs, retina, backing-scale, metal-drawable]
---

# A tab coming to the front draws at the wrong scale

## Problem

On a desk with a 1x and a 2x display, a tab that comes to the front, or a window just joined
to a tab group, draws its whole UI at half size (black around it) or at double size.

## Root cause

GPUI's macOS window keeps three scales that must agree: the Metal drawable size, the layer's
`contentsScale`, and `Window::scale_factor`, which the scene is drawn with.

- `windowDidMove:` calls `Window::bounds_changed`, which re-reads the scale from
  `-[NSWindow screen]` but leaves the drawable and the layer alone. Only
  `viewDidChangeBackingProperties`, `windowDidChangeScreen:` and `setFrameSize:` resize the
  drawable.
- A tab in the background is ordered out and has no screen, so GPUI reads a fallback of 2.0.
  Moving or resizing the group moves every tab, so a background tab's scene scale drifts away
  from its drawable.
- GPUI applies a resize or move through a callback that borrows the app. A native call made
  inside a GPUI update (`TabHost::join`'s `addTabbedWindow:ordered:`) resizes the drawable,
  but the callback fails to borrow the app and `log_err`s, so the window keeps its old scale
  and viewport.

## Fix

`rc_git_mac::window_tabs::sync_key_window_scale` sends `viewDidChangeBackingProperties` to the
key window's content subviews. GPUI's view then sets the layer scale, drawable size and scene
scale from the screen in one step. `app.rs` `sync_front_scale` calls it from a spawned task,
so the app is not borrowed, when a different tab reports `BecameFront` than the last one, and
after a new window joins a group. The check skips a plain focus change, since each sync
redraws the window and saves its frame.

## Prevention

Any `AppKit` call that can move or resize a GPUI window runs outside a GPUI update, or is
followed by `sync_front_scale`.
