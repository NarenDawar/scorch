$scoreboard players set ar_dummy probe $(i)
scoreboard players add ar_deep probe 1
execute if score ar_deep probe matches ..19999 run return run function probe:ar_deep with storage probe:ar a
