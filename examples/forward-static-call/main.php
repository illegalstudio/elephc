<?php

// forward_static_call() calls a static method like call_user_func(), but keeps
// late static binding: when the calling class is the callback's class or one
// of its descendants, static:: inside the method still names the calling
// class, as parent::method() would.

class Model
{
    public static function create(string $name, string $email = ""): string
    {
        $fields = $email === "" ? $name : "$name, $email";
        return static::class . "($fields)";
    }
}

class User extends Model
{
    public static function make(): string
    {
        // call_user_func() runs Model::create() with static = Model.
        $plain = call_user_func([Model::class, 'create'], 'name');
        // forward_static_call() runs it with static = User, the calling class.
        $forwarded = forward_static_call([Model::class, 'create'], 'name');
        // The array form takes the arguments as one array.
        $fromArray = forward_static_call_array([Model::class, 'create'], ['name', 'email']);
        return "$plain | $forwarded | $fromArray";
    }
}

class Admin extends User
{
}

echo User::make(), "\n";
// A subclass that inherits make() forwards its own name.
echo Admin::make(), "\n";

// Outside a class there is no calling class to forward, so forward_static_call()
// throws; forward_static_call_array() behaves like call_user_func_array().
try {
    forward_static_call([Model::class, 'create'], 'top');
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
echo forward_static_call_array([Model::class, 'create'], ['top']), "\n";
