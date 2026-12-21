---
title: "Numerical Stability in Aqueous Reaction Kinetics Solvers"
authors:
  - Nadia Kowalski
  - Thomas Lindholm
year: 2025
keywords:
  - reaction kinetics
  - numerical integration
  - Arrhenius equation
  - stability
pages: 2
fonts:
  - Courier
  - Times-Bold
  - Times-Italic
  - Times-Roman
lang: en
source: en-centered-math.pdf
tags:
  - article
---

# Numerical Stability in Aqueous Reaction Kinetics Solvers

Nadia Kowalski, Thomas Lindholm

*Institute for Computational Chemistry, Uppsala, Sweden, 2025*

*"Every numerical model is a bargain between physical fidelity and finite precision."*

-- H. Lindholm, Lecture Notes on Stiff Systems

> [!abstract] Abstract
> Simulating carbonate equilibria in H<sub>2</sub>O with dissolved CO<sub>2</sub> couples fast proton transfers with slow hydration steps spanning six orders of magnitude. We compare explicit midpoint stepping against damped implicit updates and verify second-order O(h<sup>2</sup>) convergence down to tolerances of 10<sup>-6</sup> mol/L.

**Keywords:** *reaction kinetics, numerical integration, Arrhenius equation, stability*

## 1. Problem Formulation

Consider the reversible hydration of dissolved carbon dioxide in pure H<sub>2</sub>O forming carbonic acid H<sub>2</sub>CO<sub>3</sub>. The temperature dependence of the forward rate coefficient k<sub>1</sub> follows the classical Arrhenius relation governed by activation energy E<sub>a</sub> and reference temperature T<sub>0</sub>:

*k*(T) = *A* * exp(-*E*<sub>*a*</sub> / (*R* * *T*))

where R = 8.314 J/(mol*K) is the universal gas constant and A is the pre-exponential frequency factor. Under mass-action kinetics, the net concentration rate and local truncation bound for step size h satisfy:

```text
d[H2CO3]/dt = k1 * [CO2] * [H2O] - k2 * [H2CO3]
en = |y(tn) - yn| <= C * h^2
```

For stiff regimes where the Jacobian eigenvalue exceeds 10<sup>4</sup> s<sup>-1</sup>, explicit schemes exhibit quadratic error amplification proportional to x<sup>2</sup> whenever the dimensionless stability product x = h * k<sub>1</sub> surpasses 2.0.

## 2. Adaptive Step-Size Algorithm

The reference solver exposes two pure routines, `arrhenius_rate` and `step_midpoint`, guarded by a minimum step floor `dt_min = 1e-6`. Listing 1 shows the core implementation used in our convergence benchmarks:

```python
def arrhenius_rate(a_pre: float, e_act: float, temp: float) -> float:
    r_gas = 8.314462618
    return a_pre * math.exp(-e_act / (r_gas * temp))

def step_midpoint(c0: float, k_fwd: float, h: float) -> float:
    k1 = -k_fwd * c0
    c_mid = c0 + 0.5 * h * k1
    k2 = -k_fwd * c_mid
    return c0 + h * k2
```

## 3. Error Analysis and Discussion

Halving the step size h reduced the maximum concentration residual by a factor of 3.98 across the smooth domain, confirming O(h<sup>2</sup>) global accuracy. Near the rapid CO<sub>2</sub> absorption transient, automatic step rejection kept mass balance error below 10<sup>-8</sup> mol/L while calling `step_midpoint` 44% fewer times than fixed-step integration.

## 4. Conclusion

Combining Arrhenius rate evaluation with adaptive midpoint stepping offers a transparent, reproducible baseline for aqueous kinetics benchmarks. When stiffness grows further, switching seamlessly to a singly diagonally implicit Runge-Kutta step preserves positivity without sacrificing O(h<sup>2</sup>) accuracy.

## References

[1] E. Hairer and G. Wanner. *Solving Ordinary Differential Equations II: Stiff and Differential-Algebraic Problems*. Springer, 2nd edition, 1996.

[2] W. Stumm and J. J. Morgan. *Aquatic Chemistry: Chemical Equilibria and Rates in Natural Waters*. Wiley, 3rd edition, 1996.

[3] L. F. Shampine and M. W. Reichelt. The MATLAB ODE suite. *SIAM Journal on Scientific Computing*, 18(1):1-22, 1997.
