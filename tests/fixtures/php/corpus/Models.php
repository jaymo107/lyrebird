<?php

namespace App\Models;

class User
{
    public function fullName(): string
    {
        return trim($this->first_name.' '.$this->last_name);
    }

    public function scopeActive($query)
    {
        return $query->where('active', true)->whereNotNull('verified_at');
    }

    public function initials(): string
    {
        $parts = explode(' ', $this->fullName());
        $letters = array_map(fn ($part) => strtoupper(substr($part, 0, 1)), $parts);

        return implode('', array_slice($letters, 0, 2));
    }

    public function hasRole(string $role): bool
    {
        foreach ($this->roles as $assigned) {
            if ($assigned->name === $role) {
                return true;
            }
        }

        return false;
    }

    public function promote(Role $role): void
    {
        if ($this->hasRole($role->name)) {
            return;
        }
        $this->roles()->attach($role->id);
        $this->touch();
        event(new UserPromoted($this, $role));
    }
}
