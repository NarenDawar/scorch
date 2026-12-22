$execute unless score #c$(i) ref matches 1 run function ref:prime
scoreboard players add $i ref 1
execute store result storage ref:s m.i int 1 run scoreboard players get $i ref
execute if score $i ref matches ..99 run function ref:outer with storage ref:s m
