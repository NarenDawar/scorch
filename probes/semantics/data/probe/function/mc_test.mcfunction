scoreboard players set mc_hit probe 99
scoreboard players set mc_miss probe 99
scoreboard players set mc_hit_s probe 99
scoreboard players set mc_miss_s probe 99
execute store result score mc_hit probe run function probe:mtest with storage probe:s hit
execute store result score mc_miss probe run function probe:mtest with storage probe:s miss
execute store success score mc_hit_s probe run function probe:mtest with storage probe:s hit
execute store success score mc_miss_s probe run function probe:mtest with storage probe:s miss
