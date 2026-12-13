# Diagrams and code

## Deploy flow

```mermaid
graph TD
    A[Push to main] --> B{Tests pass?}
    B -- yes --> C[Build image]
    B -- no --> D[Notify author]
    C --> E[Deploy to staging]
    E --> F{Smoke test}
    F -->|ok| G[Deploy to prod]
    F -->|fail| H[Roll back]
```

## State of an order

```mermaid
stateDiagram-v2
    [*] --> Placed
    Placed --> Paid
    Paid --> Shipped
    Shipped --> Delivered
    Placed --> Cancelled
    Delivered --> [*]
```

## Snippets

```rust
fn main() {
    let words: Vec<&str> = "a b c".split(' ').collect();
    println!("{words:?}");
}
```

```ts
const sum = (xs: number[]) => xs.reduce((a, b) => a + b, 0);
```

```sql
SELECT name, count(*) FROM orders GROUP BY name HAVING count(*) > 3;
```

~~~python
# tildes, because the code has ``` in it
doc = """
```
not the end
```
"""
~~~

````markdown
```js
console.log("nested fence");
```
````

```
no language
```

    indented code block
    second line

```json
{ "empty": "" }
```

```diff
- old line
+ new line
```
