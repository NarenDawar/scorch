execute store result storage ref:s m.i int 1 run scoreboard players get $i ref
execute store result storage ref:s m.v int 1 run scoreboard players get $v ref
function ref:set with storage ref:s m
scoreboard players add $i ref 1
scoreboard players add $v ref 3
execute if score $i ref < #n bench run function ref:loop
