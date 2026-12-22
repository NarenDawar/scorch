$scoreboard players set #c$(j) ref 1
scoreboard players operation $j ref += $i ref
execute store result storage ref:s m.j int 1 run scoreboard players get $j ref
execute if score $j ref matches ..99 run function ref:mark with storage ref:s m
