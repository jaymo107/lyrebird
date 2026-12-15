<?php

namespace App\Accounts;

class Statement
{
    public function summarise(Collection $entries): array
    {
        $credits = $entries->where('type', 'credit')->sum('amount');
        $debits = $entries->where('type', 'debit')->sum('amount');
        $balance = $credits - $debits;
        $largest = $entries->sortByDesc('amount')->first();
        $count = $entries->count();
        $average = $count > 0 ? $balance / $count : 0;
        $this->cache->put('ledger.balance', $balance, 3600);
        $this->logger->debug('summarised ledger');

        return compact('credits', 'debits', 'balance', 'largest', 'average');
    }
}
