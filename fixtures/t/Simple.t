use Test2::V0;

use FindBin;
use lib "$FindBin::Bin/../lib";

use Simple;

ok(Simple::hello_code());
ok(Simple::some_conditionals());

done_testing;