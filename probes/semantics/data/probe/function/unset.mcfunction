scoreboard players reset q11 probe
scoreboard players set q11_add probe 5
execute store success score q11_add_ok probe run scoreboard players operation q11_add probe += q11 probe
scoreboard players set q11_copy probe 9
execute store success score q11_copy_ok probe run scoreboard players operation q11_copy probe = q11 probe
