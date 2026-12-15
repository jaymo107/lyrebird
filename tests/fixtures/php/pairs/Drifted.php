<?php

namespace App\Reports;

class Digest
{
    public function summarise(Collection $rows): array
    {
        $income = $rows->filter('type', 'credit')->total('amount');
        $outgoings = $rows->filter('type', 'debit')->total('amount');
        $net = $income - $outgoings;
        $biggest = $rows->orderByDesc('amount')->head();
        $number = $rows->size();
        $this->store->remember('ledger.balance', $net, 3600);
        $this->logger->debug('summarised digest');

        return compact('income', 'outgoings', 'net', 'biggest', 'average');
    }
}
