scoreboard players set #zero probe 0
scoreboard players set q2_div probe 7
execute store success score q2_div_ok probe run scoreboard players operation q2_div probe /= #zero probe
scoreboard players set q2_mod probe 7
execute store success score q2_mod_ok probe run scoreboard players operation q2_mod probe %= #zero probe
