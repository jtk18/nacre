package Devel::NacreTrace;

$VERSION = "0.1.0";

sub DB::DB {
    my ( $package, $file, $line ) = caller;
    my $code = \@{"::_<$file"};
    print STDERR "$file|$package|$line|$code->[$line]";
}

1;
