# The Text tool's font list: how many fonts show at once, and the search narrowing it.
#   BIN=target/release/umber scripts/capture.sh scripts/captures/font-list.sh
# Stills: font-1-list, font-2-search.
click_text "Sphere"        # Sphere on the welcome card
pause 1.5
click_text "Got it"        # Got it, on the first tip
pause 0.5
key shift+t          # the Text tool
pause 0.5
click_text "Got it"        # Got it, on the Text tip
pause 0.5
click_text "Inter"          # the Font button in the Text bar
pause 1
click_text "Inter (built in)…" 1 500,150,900,300        # the Font row in the popover: opens the list
pause 0.8
shot font-1-list
click_text "Search fonts"      # the search box
xdotool type --delay 40 mono
pause 0.6
shot font-2-search
