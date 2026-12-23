package Nacre::Fixture::Perl544;

# Syntax new in perl 5.44: named parameters in signatures, reference
# aliases in a foreach over several variables, /xx classes over lines.
use v5.44;
use feature qw(refaliasing declared_refs enhanced_xx);
no warnings qw(experimental);

sub box ($label, :$width, :$height = undef, :$fill //= "none") {
    my $area = $width * ($height // $width);
    return "$label $area" if $fill eq "none";
    return "$label $area $fill";
}

sub totals (%lists) {
    my %sum;
    foreach my ($k, \@items) (%lists) {
        $sum{$k} += $_ for @items;
        $sum{$k} = "none" unless @items;
    }
    return join ",", map { "$_=$sum{$_}" } sort keys %sum;
}

sub is_hex ($s) {
    return $s =~ /\A [
        0-9     # digits
        a-f     # and letters
    ]+ \z/xx ? 1 : 0;
}

# constant numeric hash keys now stay numeric
sub lookup ($n) {
    my %name = (42 => "answer", 7 => "lucky");
    return $name{42} if $n == 42;
    return $name{$n} || "unknown";
}
