Check content density, label readability, spacing between touch targets, and whether navigation
or fixed actions crowd the screen edges or obscure content. Use world_xywh to understand scale;
a crop is not the device viewport. On full untransformed boards mobile_layout.boxes are
[kind, left, top, width, height, bottom gap] in board units, not resized screenshot pixels.
Use them to locate specific edge collisions and measure likely control containers against the
brief. If one unit represents a logical point, use about 44 × 44 as a touch-size reference.
Do not mistake a label or icon for its entire control. Boxes are clipped axis-aligned bounds;
they may include masked or obscured content. A truncated sample favors the top and bottom edges.
Report missing evidence. Do not certify device safe insets or runtime hit areas from artwork alone.
