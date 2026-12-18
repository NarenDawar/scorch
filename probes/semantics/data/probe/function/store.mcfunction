kill @e[type=marker,tag=probe]
execute store success score q5_s0 probe if entity @e[type=marker,tag=probe]
execute store result score q5_r0 probe if entity @e[type=marker,tag=probe]
summon marker 0 64 0 {Tags:["probe"]}
summon marker 0 64 0 {Tags:["probe"]}
summon marker 0 64 0 {Tags:["probe"]}
execute store success score q5_s3 probe if entity @e[type=marker,tag=probe]
execute store result score q5_r3 probe if entity @e[type=marker,tag=probe]
scoreboard players set #b probe 2
execute store success score q5_cmp_s probe if score #one probe < #b probe
execute store result score q5_cmp_r probe if score #one probe < #b probe
execute store success score q5_cmp_false probe if score #one probe > #b probe
kill @e[type=marker,tag=probe]
