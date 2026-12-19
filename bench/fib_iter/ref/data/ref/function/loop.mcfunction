scoreboard players operation $t ref = $a ref
scoreboard players operation $a ref = $b ref
scoreboard players operation $b ref += $t ref
scoreboard players add $i ref 1
execute if score $i ref < #n bench run function ref:loop
