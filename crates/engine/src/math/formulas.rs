pub(crate) fn formulas() -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    vec![
        (
            "Interest",
            vec![
                ("Fremskrivning", "K_n=K_0⋅(1+r)^n"),
                ("Gennemsnitsrente", "r=(K_n/K_0)^(1/n)-1"),
                ("Annuitetsopsparing", "A_n=b⋅((1+r)^n-1)/r"),
                ("Annuity loan (payment)", "y=G⋅r/(1-(1+r)^(-n))"),
            ],
        ),
        ("Quadratic", vec![("Diskriminant", "d=b^2-4⋅a⋅c"), ("Quadratic formula", "x=(-b±√(d))/(2⋅a)")]),
        (
            "Geometry",
            vec![
                ("Pythagoras", "a^2+b^2=c^2"),
                ("Cosinusrelation", "c^2=a^2+b^2-2⋅a⋅b⋅cos(C)"),
                ("Sinusrelation", "a/sin(A)=b/sin(B)"),
                ("Cirklens ligning", "(x-a)^2+(y-b)^2=r^2"),
                ("Kuglens ligning", "(x-a)^2+(y-b)^2+(z-c)^2=r^2"),
            ],
        ),
    ]
}
