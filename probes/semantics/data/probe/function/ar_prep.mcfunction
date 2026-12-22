scoreboard players add ar_new probe 0
scoreboard players set ar_keep probe 5
scoreboard players add ar_keep probe 0
scoreboard players set $a.g.3 probe 33
scoreboard players set $a.g.4 probe 44
scoreboard players set ar_lt probe 0
scoreboard players set ar_oob probe 9
scoreboard players set ar_ret probe 1
scoreboard players set ar_after probe 0
scoreboard players set ar_deep probe 0
data modify storage probe:ar a set value {i:3,j:4}
data modify storage probe:ar b set value {i:-5}
