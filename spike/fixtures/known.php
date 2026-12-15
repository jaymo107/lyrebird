<?php
// Expected in calls mode: payGold+payGems exact; payGoldLogged near; grantXp not grouped with them (different calls).
class Known
{
    public function payGold($player, $cost) { if ($player->gold < $cost) { throw new PoorException('gold'); } $player->decrement('gold', $cost); $player->refresh(); return $player->balance('gold'); }
    public function payGems($hero, $price) { if ($hero->gold < $price) { throw new PoorException('gems'); } $hero->decrement('gems', $price); $hero->refresh(); return $hero->balance('gems'); }
    public function payGoldLogged($player, $cost) { if ($player->gold < $cost) { throw new PoorException('gold'); } $player->decrement('gold', $cost); $player->refresh(); logger('paid'); return $player->balance('gold'); }
    public function grantXp($player, $xp) { if ($player->level < $xp) { throw new CapException('xp'); } $player->increment('xp', $xp); $player->save(); return $player->progress('xp'); }
}
