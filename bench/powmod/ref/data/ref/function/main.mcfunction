# tricks: load-set constant holder for /= %=, matches range, entry-guarded self-recursive loop tested at end
scoreboard players operation $b ref = #b bench
scoreboard players operation $e ref = #e bench
scoreboard players operation $m ref = #m bench
scoreboard players set $r ref 1
scoreboard players operation $b ref %= $m ref
execute if score $e ref matches 1.. run function ref:loop
scoreboard players operation #out bench = $r ref
