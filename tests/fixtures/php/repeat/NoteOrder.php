<?php

namespace App\Http\Actions;

class NoteOrder
{
    public function __invoke(Request $request, int $id)
    {
        try {
            $order = Order::findOrFail($id);
            $order->notes()->create(["body" => $request->input("note"), "user_id" => auth()->id()]);

            return redirect()->route('orders.index')->with('status', 'Note added');
        } catch (RuntimeException $e) {
            report($e);
            session()->flash('error', $e->getMessage());

            return redirect()->back()->withInput();
        }
    }
}
