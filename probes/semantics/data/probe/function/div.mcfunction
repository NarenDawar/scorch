scoreboard players set #two probe 2
scoreboard players set #mtwo probe -2
scoreboard players set q1_a probe -7
scoreboard players operation q1_a probe /= #two probe
scoreboard players set q1_b probe 7
scoreboard players operation q1_b probe /= #mtwo probe
scoreboard players set q1_c probe -7
scoreboard players operation q1_c probe %= #two probe
scoreboard players set q1_d probe 7
scoreboard players operation q1_d probe %= #mtwo probe
