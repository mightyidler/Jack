# GPUI Direct3D 11 renderer

This directory is based on the Apache-2.0 licensed `gpui_renderer_d3d11` 0.3.0 release. LTAC adds a GPU backdrop filter for the header. The renderer copies the header and its sampling margin, downsamples the region, and applies a separable blur before drawing the header tint and controls. The textures are local to the window and are discarded on device loss.

The shortcut and update labels also use a Gaussian filter on glyph coverage during text transitions. The filter is local to each glyph's atlas tile. Resting text uses the renderer's standard sampling path.

When updating GPUI, check for a native backdrop primitive before carrying this patch forward. Keep the crate version and its GPUI dependency in sync with the Windows platform crate.
