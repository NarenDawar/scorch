scoreboard players set q14_x probe -7
execute if score q14_x probe matches ..-5 run scoreboard players set q14_a probe 1
execute if score q14_x probe matches -2147483648.. run scoreboard players set q14_b probe 1
execute if score q14_x probe matches -6.. run scoreboard players set q14_c probe 1
