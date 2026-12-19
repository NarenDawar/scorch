# tricks: matches range for non-zero test, entry-guarded self-recursive loop tested at end
scoreboard players operation $a ref = #a bench
scoreboard players operation $b ref = #b bench
execute unless score $b ref matches 0 run function ref:loop
scoreboard players operation #out bench = $a ref
