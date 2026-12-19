scoreboard players operation $p ref = $n ref
scoreboard players operation $p ref %= $two ref
execute if score $p ref matches 0 run scoreboard players operation $n ref /= $two ref
execute if score $p ref matches 1 run scoreboard players operation $n ref *= $three ref
execute if score $p ref matches 1 run scoreboard players add $n ref 1
scoreboard players add $steps ref 1
execute unless score $n ref matches 1 run function ref:loop
