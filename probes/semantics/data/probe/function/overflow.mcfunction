scoreboard players set q4_add probe 2147483647
scoreboard players add q4_add probe 1
scoreboard players set q4_mul probe 65536
scoreboard players operation q4_mul probe *= q4_mul probe
scoreboard players set q4_neg probe -2147483648
scoreboard players set #m1 probe -1
scoreboard players operation q4_neg probe *= #m1 probe
