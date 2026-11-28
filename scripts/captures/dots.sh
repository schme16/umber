# The colour dots holding a material: the three tabs of the Brush paints popup (Colour, Texture,
# Material), then swapping the dots with a material in the front one.
#   BIN=target/release/umber scripts/capture.sh scripts/captures/dots.sh
# Stills: dots-1-colour, dots-2-texture, dots-3-material, dots-4-swapped. Video: dots-swap.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.3
rail_colour         # the front dot
pause 1.5
shot dots-1-colour
click_text "Texture"        # Texture
pause 0.8
click_text "Painted metal"        # a material from the shelf
pause 1
shot dots-2-texture
click_text "Material"        # Material
pause 0.8
shot dots-3-material
rail_colour         # the dot again closes it
pause 0.5
move 800 800
pause 0.5
record dots-swap
shot dots-4-before
key x
pause 1.2
shot dots-4-swapped
key x
pause 1.2
key x
pause 1.2
stop_record
