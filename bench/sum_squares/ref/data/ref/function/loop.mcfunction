scoreboard players operation $sq ref = $i ref
scoreboard players operation $sq ref *= $i ref
scoreboard players operation $t ref += $sq ref
scoreboard players add $i ref 1
execute if score $i ref < #n bench run function ref:loop
