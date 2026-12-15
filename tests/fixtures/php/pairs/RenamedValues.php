<?php

namespace App\Quotes;

class Quote
{
    public function calculateTotals(array $rows, float $vat): array
    {
        $sum = 0;
        $rebate = 0;
        foreach ($rows as $row) {
            $sum += $row['cost'] * $row['units'];
            if ($row['units'] >= 25) {
                $rebate += $row['cost'] * $row['units'] * 0.12;
            }
        }
        $net = $sum - $rebate;
        $levy = round($net * $vat, 4);
        $this->subtotal = $sum;
        $this->discount = $rebate;
        $this->tax = $levy;

        return ['subtotal' => $sum, 'discount' => $rebate, 'tax' => $levy, 'total' => $net + $levy];
    }
}
