<?php

namespace App\Http\Actions;

class ArchiveOrder
{
    public function __invoke(Request $request, int $id)
    {
        try {
            $orders = Order::where("customer_id", $id)->where("status", "closed")->get();
            $orders->each->archive();
            Cache::tags(["orders"])->flush();
            $this->audit->record("archived", $orders->pluck("id"));

            return redirect()->route('orders.index')->with('status', 'Orders archived');
        } catch (RuntimeException $e) {
            report($e);
            session()->flash('error', $e->getMessage());

            return redirect()->back()->withInput();
        }
    }
}
