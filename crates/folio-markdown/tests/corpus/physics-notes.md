# Damped oscillator

Lecture 7 notes, cleaned up a bit.

## Setup

A mass $m$ on a spring with constant $k$, with friction proportional to velocity, $F = -b\dot x$.
Newton gives

$$
m\ddot x + b\dot x + kx = 0
$$

Divide by $m$ and write $\omega_0^2 = k/m$, $\gamma = b/(2m)$:

$$
\ddot x + 2\gamma\dot x + \omega_0^2 x = 0
$$

## Three cases

Try $x = e^{\lambda t}$. Then $\lambda = -\gamma \pm \sqrt{\gamma^2 - \omega_0^2}$.

| Case | Condition | Solution |
|:-----|:---------:|:---------|
| underdamped | $\gamma < \omega_0$ | $x = A e^{-\gamma t}\cos(\omega_d t + \varphi)$ |
| critical | $\gamma = \omega_0$ | $x = (A + Bt)e^{-\gamma t}$ |
| overdamped | $\gamma > \omega_0$ | sum of two decaying exponentials |

with $\omega_d = \sqrt{\omega_0^2 - \gamma^2}$.

> [!note] Why critical damping matters
> Car shocks and door closers are tuned near $\gamma = \omega_0$: fastest return without overshoot.
>
> $$
> t_{\text{settle}} \approx \frac{4}{\gamma}
> $$

## Energy

$E = \tfrac12 m\dot x^2 + \tfrac12 kx^2$, and

$$
\frac{dE}{dt} = -b\dot x^2 \le 0
$$

so energy only goes down. The quality factor $Q = \omega_0 / (2\gamma)$ counts roughly how many
radians it takes for the energy to drop by a factor of $e$.

## Exercises

1. Show that for $\gamma \ll \omega_0$, $\omega_d \approx \omega_0 (1 - \gamma^2 / 2\omega_0^2)$.
2. A guitar string has $Q \approx 1000$ at 440 Hz. How long until it's at $1/e$ of its energy?
   - hint: $\tau = Q / \omega_0$
   - answer: about $0.36$ s
3. Prices aren't math: the textbook cost $45 and the solutions $12.
