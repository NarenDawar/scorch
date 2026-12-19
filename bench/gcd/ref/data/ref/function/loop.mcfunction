scoreboard players operation $t ref = $a ref
scoreboard players operation $t ref %= $b ref
scoreboard players operation $a ref = $b ref
scoreboard players operation $b ref = $t ref
execute unless score $b ref matches 0 run function ref:loop
