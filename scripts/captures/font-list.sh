# The Text tool's font list: how many fonts show at once, and the search narrowing it.
#   BIN=target/release/umber scripts/capture.sh scripts/captures/font-list.sh
# Stills: font-1-list, font-2-search.
click_text "Sphere" 763 574        # Sphere on the welcome card
pause 1.5
click_text "Got it" 839 278        # Got it, on the first tip
pause 0.5
key shift+t          # the Text tool
pause 0.5
click_text "Got it" 839 278        # Got it, on the Text tip
pause 0.5
click_text "Inter" 584 92          # the Font button in the Text bar
pause 1
click 684 188                      # the Font row in the popover: opens the list
pause 0.8
shot font-1-list
click_text "Search fonts" 640 225      # the search box
xdotool type --delay 40 mono
pause 0.6
shot font-2-search
